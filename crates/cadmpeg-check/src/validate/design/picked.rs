// SPDX-License-Identifier: Apache-2.0
//! The rules of §6.4 to §6.6 that read what a feature's picks resolve to in
//! their stored anchored states: a face is planar, cylindrical, or a bend
//! face; a body is solid or a sheet; an entity belongs to a picked body; an
//! edge meets a corner's vertex; edges share one vertex or divide a sheet; a
//! setback fits its edge; a point lies on a face.
//!
//! A pick is read in each stored state its anchor names, where the feature's
//! definition in that state's configuration, or in an arrangement of its
//! scope over that configuration, is the one that holds it, and only where it
//! resolves without a context: by its `resolved` entities, else by the
//! entities its name matches. A surface or curve the document does not state
//! analytically is not judged.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ops::dressup::{BlendControls, ChamferSize, EdgeSetback, Setbacks};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, Convert, ConvertBend, ConvertFrom, FlangeWidth, SheetMetalKind, StampForm,
    StampOutline,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, Picked, Selection};
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::{Check, Finding, Ruled};
use cadmpeg_ir::rule_name;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::topology::BodyKind;

use super::frames::{self, values_frame};
use super::index::DesignIndex;
use super::matching::{targeted_topology, Matcher, Matchers, ReverseTopology, StateTopology};
use super::selections::{anchored_states, Site, Stored};
use super::Holder;
use apart::{straight_length, surface_distance};

pub(super) fn check<'a>(
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let ir = index.records.ir;
    let reverse = OnceCell::new();
    let mut overrides_by_feature: HashMap<&'a str, Vec<&'a FeatureDefinition>> = HashMap::new();
    for overrides in ir
        .design
        .configurations
        .iter()
        .map(|configuration| &configuration.overrides)
        .chain(
            ir.design
                .arrangements
                .iter()
                .map(|arrangement| &arrangement.overrides),
        )
    {
        for (feature_id, state) in &overrides.features {
            if let Some(definition) = &state.definition {
                overrides_by_feature
                    .entry(feature_id.as_str())
                    .or_default()
                    .push(definition);
            }
        }
    }
    let mut seen: HashSet<Finding> = findings.iter().cloned().collect();
    for feature in &ir.design.features {
        let overrides = overrides_by_feature
            .get(feature.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut probe = Probe {
            index,
            matchers,
            reverse: &reverse,
            feature,
            definition: &feature.definition,
            linear: ir.tolerances.linear.get(),
            findings: Vec::new(),
        };
        for definition in std::iter::once(&feature.definition).chain(overrides.iter().copied()) {
            probe.definition = definition;
            probe.operation(&definition.operation);
            probe.chain_operation(&definition.operation)?;
        }
        for finding in probe.findings {
            if seen.insert(finding.clone()) {
                findings.push(finding);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entity<'a> {
    Body(&'a str),
    Face(&'a str),
    Edge(&'a str),
    Vertex(&'a str),
    Other,
}

impl<'a> Entity<'a> {
    fn id(self) -> Option<&'a str> {
        match self {
            Self::Body(id) | Self::Face(id) | Self::Edge(id) | Self::Vertex(id) => Some(id),
            Self::Other => None,
        }
    }

    /// The entity `id` where the state holds it.
    fn of_id(topology: &StateTopology<'a>, id: &'a str) -> Option<Self> {
        if topology.bodies.contains_key(id) {
            Some(Self::Body(id))
        } else if topology.faces.contains_key(id) {
            Some(Self::Face(id))
        } else if topology.edges.contains_key(id) {
            Some(Self::Edge(id))
        } else if topology.vertices.contains_key(id) {
            Some(Self::Vertex(id))
        } else if topology.surfaces.contains_key(id)
            || topology.curves.contains_key(id)
            || topology.subds.contains_key(id)
        {
            Some(Self::Other)
        } else {
            None
        }
    }
}

struct InState<'a> {
    matcher: Rc<Matcher<'a>>,
    stored: Stored<'a>,
    configuration: Option<&'a str>,
}

fn picks<O: MemberOrder>(selection: &Selection<O>) -> &[Picked] {
    super::ops::picks::named(selection).unwrap_or(&[])
}

fn is_resolvable_pick(pick: &Picked) -> bool {
    pick.context.is_none()
        && (pick
            .resolved
            .as_ref()
            .is_some_and(|resolved| !resolved.is_empty())
            || matches!(pick.target, PickTarget::Entity(_)))
}

fn has_resolvable_picks<O: MemberOrder>(selection: &Selection<O>) -> bool {
    picks(selection).iter().any(is_resolvable_pick)
}

fn all_resolvable_picks<O: MemberOrder>(selection: &Selection<O>) -> bool {
    let members = picks(selection);
    !members.is_empty() && members.iter().all(is_resolvable_pick)
}

fn resolve_pick_ids<'a>(matcher: &Matcher<'a>, pick: &'a Picked) -> Option<Vec<&'a str>> {
    matcher.picked(pick)
}

fn resolve_selection_ids<'a, O: MemberOrder>(
    matcher: &Matcher<'a>,
    selection: &'a Selection<O>,
) -> Vec<Option<Vec<&'a str>>> {
    picks(selection)
        .iter()
        .map(|pick| matcher.picked(pick))
        .collect()
}

fn push_ids<'a>(ids: &[Option<Vec<&'a str>>], into: &mut Vec<&'a str>) {
    for group in ids.iter().flatten() {
        into.extend(group.iter().copied());
    }
}

fn entities_from<'a>(
    topology: &StateTopology<'a>,
    ids: Option<&[&'a str]>,
) -> Option<Vec<Entity<'a>>> {
    let found: Vec<_> = ids?
        .iter()
        .filter_map(|&id| Entity::of_id(topology, id))
        .collect();
    (!found.is_empty()).then_some(found)
}

fn resolved_from<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
) -> Vec<Entity<'a>> {
    groups
        .iter()
        .filter_map(|group| entities_from(topology, group.as_deref()))
        .flatten()
        .collect()
}

fn all_from<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
) -> Option<Vec<Entity<'a>>> {
    if groups.is_empty() {
        return None;
    }
    let mut found = Vec::new();
    for group in groups {
        found.extend(entities_from(topology, group.as_deref())?);
    }
    Some(found)
}

fn all_of_kind<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
    extract: impl Fn(Entity<'a>) -> Option<&'a str>,
) -> Option<Vec<&'a str>> {
    all_from(topology, groups)?
        .into_iter()
        .map(extract)
        .collect()
}

fn sole_of_kind<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
    extract: impl Fn(Entity<'a>) -> Option<&'a str>,
) -> Option<&'a str> {
    match all_of_kind(topology, groups, extract)?.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

fn surface_shape<'a>(
    topology: &StateTopology<'a>,
    face: &str,
) -> Option<(&'a SolvedSurfaceGeometry, bool)> {
    let face = topology.faces.get(face)?;
    let geometry = topology
        .surfaces
        .get(face.surface.as_str())?
        .geometry
        .solved()?;
    let rigid = geometry
        .placements()
        .all(cadmpeg_ir::transform::Transform::is_proper_rigid);
    Some((geometry.unplaced(), rigid))
}

fn planar(topology: &StateTopology<'_>, face: &str) -> Option<bool> {
    match surface_shape(topology, face)?.0 {
        SolvedSurfaceGeometry::Plane(_) => Some(true),
        SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_) => Some(false),
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    }
}

fn cylindrical(topology: &StateTopology<'_>, face: &str) -> Option<bool> {
    let (geometry, rigid) = surface_shape(topology, face)?;
    match geometry {
        SolvedSurfaceGeometry::Cylinder(_) => rigid.then_some(true),
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_) => Some(false),
        SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    }
}

fn position(topology: &StateTopology<'_>, vertex: &str) -> Option<Point3> {
    let point = topology.vertices.get(vertex)?.point.as_str();
    Some(topology.points.get(point)?.position().get())
}

struct Probe<'p, 'a> {
    index: &'p DesignIndex<'a>,
    matchers: &'p Matchers<'a>,
    reverse: &'p OnceCell<ReverseTopology<'a>>,
    feature: &'a Feature,
    definition: &'a FeatureDefinition,
    linear: f64,
    findings: Vec<Finding>,
}

impl<'a> Probe<'_, 'a> {
    fn error(&mut self, message: Ruled<'_>) {
        super::error(&mut self.findings, self.feature.id.as_str(), message);
    }

    fn warning(&mut self, message: Ruled<'_>) {
        super::warning(&mut self.findings, self.feature.id.as_str(), message);
    }

    fn topology_for(
        &self,
        state: &InState<'a>,
        seeds: &[&'a str],
        include_loops: bool,
    ) -> Option<StateTopology<'a>> {
        if seeds.is_empty() {
            return None;
        }
        let reverse = self
            .reverse
            .get_or_init(|| ReverseTopology::build(self.matchers.states()));
        targeted_topology(
            self.matchers.states(),
            reverse,
            &state.stored,
            seeds,
            include_loops,
        )
    }

    fn states(&self, anchor: &'a Anchor) -> Vec<InState<'a>> {
        let records = &self.index.records;
        let site = Site {
            holder: Holder::Definition(self.feature),
            anchor,
            owner: self.index.owner_definition(self.feature.id.as_str()),
        };
        let scope = records.scope_of(cadmpeg_ir::queries::design::MemberKey::Feature(
            self.feature.id.as_str(),
        ));
        anchored_states(self.index, self.matchers.states(), site)
            .into_iter()
            .filter_map(|stored| {
                let configuration = stored.configuration(records);
                let defined = |arrangement| {
                    records
                        .definition_in(self.feature, configuration, arrangement)
                        .is_some_and(|definition| std::ptr::eq(definition, self.definition))
                };
                let arranged = records.ir.design.arrangements.iter().any(|arrangement| {
                    scope.is_some_and(|scope| arrangement.scope.as_str() == scope)
                        && arrangement
                            .configuration
                            .as_ref()
                            .is_none_or(|named| configuration == Some(named.as_str()))
                        && defined(Some(arrangement))
                });
                (defined(None) || arranged).then_some(())?;
                Some(InState {
                    matcher: self.matchers.get(&stored)?,
                    stored,
                    configuration,
                })
            })
            .collect()
    }

    /// The value of a point construction in a state's configuration, carried
    /// into the definition's frame by the placement resolved in that
    /// configuration (§5.2): the active configuration's is `resolved`.
    fn point_in(
        &self,
        construction: &'a Construction<kinds::Point>,
        configuration: Option<&str>,
    ) -> Option<Point3> {
        let feature = self.feature.id.as_str();
        let active = self
            .index
            .owner_definition(feature)
            .and_then(|owner| self.index.records.scopes.get(owner.as_str()))
            .and_then(|scope| scope.active_configuration.as_ref())
            .map(ConfigurationId::as_str);
        let configuration = configuration.filter(|configuration| Some(*configuration) != active);
        let value = match configuration {
            None => construction.resolved.as_ref(),
            Some(configuration) => construction
                .resolved_in
                .iter()
                .find(|(id, _)| id.as_str() == configuration)
                .map(|(_, value)| value),
        }?;
        let frame = values_frame(&self.index.records, feature, configuration)?;
        frames::point(frame, value.get())
    }

    fn operation(&mut self, operation: &'a FeatureOperation) {
        match operation {
            FeatureOperation::SheetMetal(sheet) => self.sheet_metal(&sheet.kind),
            FeatureOperation::Graft(graft) => {
                self.body_kinds(&graft.body, "Graft.body", "a solid body", |kind| {
                    matches!(kind, BodyKind::Sheet | BodyKind::Wire)
                });
                self.body_kinds(&graft.sheet, "Graft.sheet", "a sheet body", |kind| {
                    matches!(kind, BodyKind::Solid | BodyKind::Wire)
                });
            }
            FeatureOperation::Unsew(unsew) => self.unsew(&unsew.edges),
            FeatureOperation::Split(split) => self.split_pieces(&split.mode),
            FeatureOperation::TransformBodies(transform) => self.mates(transform),
            FeatureOperation::Knit(knit) => self.federation(knit),
            FeatureOperation::Fillet(fillet) => self.corners(&fillet.controls),
            FeatureOperation::Chamfer(chamfer) => {
                self.corners(&chamfer.controls);
                for set in &chamfer.sets {
                    if let Some(ChamferSize::Vertex(setbacks)) = &set.size {
                        self.vertex_chamfer(setbacks);
                    }
                }
            }
            _ => {}
        }
    }

    fn sheet_metal(&mut self, kind: &'a SheetMetalKind) {
        match kind {
            SheetMetalKind::Unfold { fixed, bends } => {
                if let Some(fixed) = fixed {
                    self.planar_faces(fixed, "Unfold.fixed");
                }
                if let Some(BendSet::Selected(bends)) = bends {
                    self.bend_faces(bends, "BendSet::Selected");
                }
            }
            SheetMetalKind::Refold {
                bends: Some(BendSet::Selected(bends)),
            } => self.bend_faces(bends, "BendSet::Selected"),
            SheetMetalKind::FlatPattern { fixed: Some(fixed) } => {
                self.planar_faces(fixed, "FlatPattern.fixed");
            }
            SheetMetalKind::ExtrudedHole {
                bore,
                entry: Some(entry),
                ..
            } => {
                self.planar_faces(entry, "ExtrudedHole.entry");
                self.circle_center(entry, bore);
            }
            SheetMetalKind::Stamp { entry, form, .. } => {
                if let Some(entry) = entry {
                    self.planar_faces(entry, "Stamp.entry");
                    if let StampForm::Raised { outline, .. } = form {
                        self.circle_center(entry, outline);
                    }
                }
                if let StampForm::StiffeningRib { bend, at, .. } = form {
                    self.bend_faces(bend, "StiffeningRib.bend");
                    self.rib_point(bend, at);
                }
            }
            SheetMetalKind::Convert(convert) => self.convert(convert),
            SheetMetalKind::BreakCorner { corners, .. } => self.break_corner(corners),
            SheetMetalKind::Flange(flange) => {
                if let Some(FlangeWidth::FromEnds { first, second }) = &flange.width {
                    self.setbacks_fit(
                        &flange.edges,
                        first.as_ref().and_then(Dimension::literal),
                        second.as_ref().and_then(Dimension::literal),
                    );
                }
            }
            SheetMetalKind::ContourFlange {
                edges: Some(edges),
                width: Some(FlangeWidth::FromEnds { first, second }),
                ..
            } => self.setbacks_fit(
                edges,
                first.as_ref().and_then(Dimension::literal),
                second.as_ref().and_then(Dimension::literal),
            ),
            _ => {}
        }
    }

    fn collect_across_states<O: MemberOrder>(
        &self,
        selection: &'a Selection<O>,
        require_all: bool,
        include_loops: bool,
        mut collect: impl FnMut(
            &InState<'a>,
            &StateTopology<'a>,
            &[Option<Vec<&'a str>>],
            &mut BTreeSet<&'a str>,
        ),
    ) -> BTreeSet<&'a str> {
        let ready = if require_all {
            all_resolvable_picks(selection)
        } else {
            has_resolvable_picks(selection)
        };
        if !ready {
            return BTreeSet::new();
        }
        let mut found = BTreeSet::new();
        for state in self.states(&selection.at) {
            let groups = resolve_selection_ids(&state.matcher, selection);
            if require_all && groups.iter().any(Option::is_none) {
                continue;
            }
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, include_loops) else {
                continue;
            };
            collect(&state, &topology, &groups, &mut found);
        }
        found
    }

    fn check_face_planarity<O: MemberOrder>(
        &mut self,
        selection: &'a Selection<O>,
        want_planar: bool,
        rule: &cadmpeg_ir::report::check::RuleName,
        prefix: std::fmt::Arguments<'_>,
        suffix: &str,
    ) {
        let bad =
            self.collect_across_states(selection, false, false, |_, topology, groups, bad| {
                for entity in resolved_from(topology, groups) {
                    if let Entity::Face(face) = entity {
                        if planar(topology, face) == Some(!want_planar) {
                            bad.insert(face);
                        }
                    }
                }
            });
        for face in bad {
            self.error(Ruled {
                rule,
                message: format_args!("{prefix} {face}{suffix}"),
            });
        }
    }

    /// `Unfold.fixed`, `FlatPattern.fixed`, `ExtrudedHole.entry`, and
    /// `Stamp.entry` select a planar face (§6.6).
    fn planar_faces<O: MemberOrder>(&mut self, selection: &'a Selection<O>, field: &str) {
        self.check_face_planarity(
            selection,
            true,
            &(Check::Design, rule_name!("design.picked-face-not-planar")).1,
            format_args!("{field} picks face"),
            ", which is not planar",
        );
    }

    /// `BendSet::Selected` and `StiffeningRib.bend` select bend faces, which
    /// are not planar (§6.6).
    fn bend_faces<O: MemberOrder>(&mut self, selection: &'a Selection<O>, field: &str) {
        self.check_face_planarity(
            selection,
            false,
            &(Check::Design, rule_name!("design.bend-pick-planar-face")).1,
            format_args!("{field} picks planar face"),
            ", which is no bend face",
        );
    }

    fn one_face(topology: &StateTopology<'a>, groups: &[Option<Vec<&'a str>>]) -> Option<&'a str> {
        sole_of_kind(topology, groups, |entity| match entity {
            Entity::Face(face) => Some(face),
            _ => None,
        })
    }

    fn check_point_on_face<O: MemberOrder>(
        &mut self,
        selection: &'a Selection<O>,
        point: &'a Construction<kinds::Point>,
        require_planar: bool,
        rule: &cadmpeg_ir::report::check::RuleName,
        prefix: &str,
    ) {
        let off =
            self.collect_across_states(selection, true, false, |state, topology, groups, off| {
                let Some(point) = self.point_in(point, state.configuration) else {
                    return;
                };
                let Some(face) = Self::one_face(topology, groups) else {
                    return;
                };
                if require_planar && planar(topology, face) != Some(true) {
                    return;
                }
                let tolerance = self.face_tolerance(topology, face);
                if surface_distance(topology, face, point)
                    .is_some_and(|distance| distance > tolerance)
                {
                    off.insert(face);
                }
            });
        for face in off {
            self.warning(Ruled {
                rule,
                message: format_args!("{prefix} {face}"),
            });
        }
    }

    /// A `Circle` outline's `center` lies on the entry face's plane (§6.6,
    /// Warning).
    fn circle_center<O: MemberOrder>(
        &mut self,
        entry: &'a Selection<O>,
        outline: &'a StampOutline,
    ) {
        let StampOutline::Circle { center, .. } = outline else {
            return;
        };
        self.check_point_on_face(
            entry,
            center,
            true,
            &(
                Check::Design,
                rule_name!("design.circle-outline-center-off-entry-plane"),
            )
                .1,
            "a Circle outline's center does not lie on the plane of entry face",
        );
    }

    /// A `StiffeningRib.at` lies on the bend face (§6.6, Warning).
    fn rib_point<O: MemberOrder>(
        &mut self,
        bend: &'a Selection<O>,
        at: &'a Construction<kinds::Point>,
    ) {
        self.check_point_on_face(
            bend,
            at,
            false,
            &(
                Check::Design,
                rule_name!("design.stiffening-rib-point-off-bend"),
            )
                .1,
            "a StiffeningRib's at does not lie on bend face",
        );
    }

    fn face_tolerance(&self, topology: &StateTopology<'_>, face: &str) -> f64 {
        topology
            .faces
            .get(face)
            .and_then(|face| face.tolerance)
            .map_or(self.linear, |tolerance| tolerance.get().max(self.linear))
    }

    /// A `Convert.fixed` picks a face of the solid `body` picks, each
    /// `ConvertBend::Edge.edge` an edge of it, and each `ConvertBend::Face.face`
    /// a cylindrical face of it (§6.6).
    fn convert(&mut self, convert: &'a Convert) {
        let bends: &[ConvertBend] = match &convert.from {
            ConvertFrom::Faces { bends, .. } => bends,
            ConvertFrom::ThinSolid => &[],
        };
        let mut outside: BTreeSet<(&'static str, &'a str)> = BTreeSet::new();
        if all_resolvable_picks(&convert.body) {
            for state in self.states(&convert.body.at) {
                let body_groups = resolve_selection_ids(&state.matcher, &convert.body);
                if body_groups.iter().any(Option::is_none) {
                    continue;
                }
                let mut seeds = Vec::new();
                push_ids(&body_groups, &mut seeds);
                let mut face_checks = Vec::new();
                if convert.fixed.at == convert.body.at && has_resolvable_picks(&convert.fixed) {
                    let groups = resolve_selection_ids(&state.matcher, &convert.fixed);
                    push_ids(&groups, &mut seeds);
                    face_checks.push(("Convert.fixed", groups));
                }
                let mut edge_checks = Vec::new();
                for bend in bends {
                    match bend {
                        ConvertBend::Face { face }
                            if face.at == convert.body.at && has_resolvable_picks(face) =>
                        {
                            let groups = resolve_selection_ids(&state.matcher, face);
                            push_ids(&groups, &mut seeds);
                            face_checks.push(("ConvertBend::Face.face", groups));
                        }
                        ConvertBend::Edge { edge, .. }
                            if edge.at == convert.body.at && has_resolvable_picks(edge) =>
                        {
                            let groups = resolve_selection_ids(&state.matcher, edge);
                            push_ids(&groups, &mut seeds);
                            edge_checks.push(groups);
                        }
                        ConvertBend::Face { .. } | ConvertBend::Edge { .. } => {}
                    }
                }
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let Some(entities) = all_from(&topology, &body_groups) else {
                    continue;
                };
                let bodies: Option<BTreeSet<&str>> = entities
                    .iter()
                    .map(|entity| match entity {
                        Entity::Body(body) => Some(*body),
                        _ => None,
                    })
                    .collect();
                let Some(bodies) = bodies else { continue };
                let face_outside = |face: &str| {
                    topology
                        .face_body(face)
                        .is_some_and(|body| !bodies.contains(body.id.as_str()))
                };
                for groups in &edge_checks {
                    for entity in resolved_from(&topology, groups) {
                        if let Entity::Edge(id) = entity {
                            let held = topology.edge_bodies(id);
                            if !held.is_empty() && held.is_disjoint(&bodies) {
                                outside.insert(("ConvertBend::Edge.edge", id));
                            }
                        }
                    }
                }
                for (field, groups) in &face_checks {
                    for entity in resolved_from(&topology, groups) {
                        if let Entity::Face(face) = entity {
                            if face_outside(face) {
                                outside.insert((field, face));
                            }
                        }
                    }
                }
            }
        }
        for (field, entity) in outside {
            self.error(cadmpeg_ir::rule!(
                "design.convert-pick-outside-solid",
                "{field} picks {entity}, which is no entity of the solid Convert.body picks"
            ));
        }
        let mut flat = BTreeSet::new();
        for bend in bends {
            let ConvertBend::Face { face } = bend else {
                continue;
            };
            if !has_resolvable_picks(face) {
                continue;
            }
            for state in self.states(&face.at) {
                let groups = resolve_selection_ids(&state.matcher, face);
                let mut seeds = Vec::new();
                push_ids(&groups, &mut seeds);
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                for entity in resolved_from(&topology, &groups) {
                    if let Entity::Face(id) = entity {
                        if cylindrical(&topology, id) == Some(false) {
                            flat.insert(id);
                        }
                    }
                }
            }
        }
        for face in flat {
            self.error(cadmpeg_ir::rule!(
                "design.convert-bend-face-not-cylindrical",
                "ConvertBend::Face.face picks face {face}, which is not cylindrical"
            ));
        }
    }

    /// `Graft.body` picks a solid body and `Graft.sheet` sheet bodies or
    /// faces (§6.5): a picked body of a kind `refused` holds is reported.
    fn body_kinds<O: MemberOrder>(
        &mut self,
        selection: &'a Selection<O>,
        field: &str,
        wanted: &str,
        refused: impl Fn(&BodyKind) -> bool,
    ) {
        let wrong =
            self.collect_across_states(selection, false, false, |_, topology, groups, wrong| {
                for entity in resolved_from(topology, groups) {
                    if let Entity::Body(id) = entity {
                        if topology
                            .bodies
                            .get(id)
                            .is_some_and(|body| refused(&body.kind))
                        {
                            wrong.insert(id);
                        }
                    }
                }
            });
        for body in wrong {
            self.error(cadmpeg_ir::rule!(
                "design.graft-pick-body-wrong-kind",
                "{field} picks body {body}, which is not {wanted}"
            ));
        }
    }

    /// Each `Unsew.edges` pick is an edge that two faces of one sheet body
    /// share, and the picked edges divide that sheet into two pieces (§6.6).
    fn unsew<O: MemberOrder>(&mut self, selection: &'a Selection<O>) {
        if !has_resolvable_picks(selection) {
            return;
        }
        let mut unshared = BTreeSet::new();
        let mut undivided = BTreeSet::new();
        for state in self.states(&selection.at) {
            let groups = resolve_selection_ids(&state.matcher, selection);
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let entities = all_from(&topology, &groups);
            let found = entities
                .clone()
                .unwrap_or_else(|| resolved_from(&topology, &groups));
            let mut sheets = BTreeSet::new();
            let mut every_shared = true;
            for entity in &found {
                let Entity::Edge(edge) = *entity else {
                    every_shared = false;
                    continue;
                };
                match shared_sheet(&topology, edge) {
                    Shared::Sheet(body) => {
                        sheets.insert(body);
                    }
                    Shared::No => {
                        every_shared = false;
                        unshared.insert(edge);
                    }
                    Shared::Unknown => every_shared = false,
                }
            }
            let complete = entities.is_some() && every_shared;
            if let (true, [sheet]) = (complete, Vec::from_iter(sheets).as_slice()) {
                let picked: BTreeSet<&str> = found
                    .iter()
                    .filter_map(|entity| match entity {
                        Entity::Edge(edge) => Some(*edge),
                        _ => None,
                    })
                    .collect();
                if let Some(full) = state.matcher.topology() {
                    if pieces(&full, sheet, &picked) != 2 {
                        undivided.insert(*sheet);
                    }
                }
            }
        }
        for edge in unshared {
            self.error(cadmpeg_ir::rule!(
                "design.unsew-edge-not-shared-sheet",
                "Unsew.edges picks {edge}, which is no edge that two faces of one sheet body share"
            ));
        }
        for sheet in undivided {
            self.error(cadmpeg_ir::rule!(
                "design.unsew-edges-do-not-divide-sheet",
                "the edges Unsew.edges picks do not divide sheet body {sheet} into two pieces"
            ));
        }
    }

    /// Each `EdgeSetback.edge` of a corner's `PerEdge` setbacks is incident to
    /// the corner's vertex (§6.4).
    fn corners(&mut self, controls: &'a BlendControls) {
        let mut apart = BTreeSet::new();
        for corner in &controls.corners {
            let Some(Setbacks::PerEdge(setbacks)) = &corner.setbacks else {
                continue;
            };
            if !has_resolvable_picks(&corner.vertex) {
                continue;
            }
            let matching: Vec<_> = setbacks
                .iter()
                .filter(|setback| {
                    setback.edge.at == corner.vertex.at && has_resolvable_picks(&setback.edge)
                })
                .collect();
            if matching.is_empty() {
                continue;
            }
            for state in self.states(&corner.vertex.at) {
                let vertex_groups = resolve_selection_ids(&state.matcher, &corner.vertex);
                let mut seeds = Vec::new();
                push_ids(&vertex_groups, &mut seeds);
                let edge_groups: Vec<_> = matching
                    .iter()
                    .map(|setback| {
                        let groups = resolve_selection_ids(&state.matcher, &setback.edge);
                        push_ids(&groups, &mut seeds);
                        groups
                    })
                    .collect();
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let vertices: BTreeSet<&str> = resolved_from(&topology, &vertex_groups)
                    .into_iter()
                    .filter_map(|entity| match entity {
                        Entity::Vertex(vertex) => Some(vertex),
                        _ => None,
                    })
                    .collect();
                let [vertex] = Vec::from_iter(vertices)[..] else {
                    continue;
                };
                for groups in &edge_groups {
                    for entity in resolved_from(&topology, groups) {
                        let Entity::Edge(edge) = entity else {
                            continue;
                        };
                        let incident = topology
                            .edges
                            .get(edge)
                            .is_some_and(|edge| edge.vertices().any(|end| end.as_str() == vertex));
                        if !incident {
                            apart.insert((edge, vertex));
                        }
                    }
                }
            }
        }
        for (edge, vertex) in apart {
            self.error(cadmpeg_ir::rule!(
                "design.edge-setback-edge-not-incident",
                "EdgeSetback.edge picks {edge}, which does not end at the corner's vertex {vertex}"
            ));
        }
    }

    /// A `ChamferSize::Vertex`'s three edges meet at one vertex (§6.4).
    fn vertex_chamfer(&mut self, setbacks: &'a [EdgeSetback]) {
        let [first, ..] = setbacks else {
            return;
        };
        if setbacks.len() != 3
            || setbacks.iter().any(|setback| {
                setback.edge.at != first.edge.at || !all_resolvable_picks(&setback.edge)
            })
        {
            return;
        }
        let mut apart = false;
        for state in self.states(&first.edge.at) {
            let mut seeds = Vec::new();
            let edge_groups: Vec<_> = setbacks
                .iter()
                .map(|setback| {
                    let groups = resolve_selection_ids(&state.matcher, &setback.edge);
                    push_ids(&groups, &mut seeds);
                    groups
                })
                .collect();
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let edges: Option<Vec<&str>> = edge_groups
                .iter()
                .map(|groups| match all_from(&topology, groups)?.as_slice() {
                    [Entity::Edge(edge)] => Some(*edge),
                    _ => None,
                })
                .collect();
            let Some(edges) = edges else { continue };
            let mut shared: Option<BTreeSet<&str>> = None;
            for edge in edges {
                let ends: BTreeSet<&str> = topology
                    .edges
                    .get(edge)
                    .into_iter()
                    .flat_map(|edge| edge.vertices())
                    .map(VertexId::as_str)
                    .collect();
                shared = Some(match shared {
                    None => ends,
                    Some(shared) => shared.intersection(&ends).copied().collect(),
                });
            }
            apart |= shared.is_none_or(|shared| shared.is_empty());
        }
        if apart {
            self.error(cadmpeg_ir::rule!(
                "design.chamfer-vertex-edges-meet-no-vertex",
                "a ChamferSize::Vertex's three edges do not meet at one vertex"
            ));
        }
    }

    /// A `FlangeWidth::FromEnds`'s `first` and `second` together do not exceed
    /// the edge's length (§6.6, Warning). Only a straight edge's length is
    /// read.
    fn setbacks_fit<O: MemberOrder>(
        &mut self,
        edges: &'a Selection<O>,
        first: Option<NonNegativeLength>,
        second: Option<NonNegativeLength>,
    ) {
        let (Some(first), Some(second)) = (first, second) else {
            return;
        };
        if !has_resolvable_picks(edges) {
            return;
        }
        let setback = first.get() + second.get();
        let mut short = BTreeMap::new();
        for state in self.states(&edges.at) {
            let groups = resolve_selection_ids(&state.matcher, edges);
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            for entity in resolved_from(&topology, &groups) {
                let Entity::Edge(edge) = entity else {
                    continue;
                };
                if let Some(length) = straight_length(&topology, edge) {
                    if setback > length + self.linear {
                        short.insert(edge, length);
                    }
                }
            }
        }
        for (edge, length) in short {
            self.warning(cadmpeg_ir::rule!(
                "design.from-ends-setbacks-exceed-edge",
                "FlangeWidth::FromEnds setbacks ({setback}) exceed length {length} of edge {edge}"
            ));
        }
    }
}

enum Shared<'a> {
    Sheet(&'a str),
    No,
    Unknown,
}

fn shared_sheet<'a>(topology: &StateTopology<'a>, edge: &str) -> Shared<'a> {
    let faces: Vec<&str> = topology
        .edge_faces
        .get(edge)
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let [first, second] = faces[..] else {
        return Shared::No;
    };
    let (Some(first), Some(second)) = (topology.face_body(first), topology.face_body(second))
    else {
        return Shared::Unknown;
    };
    if first.id != second.id {
        return Shared::No;
    }
    match first.kind {
        BodyKind::Sheet => Shared::Sheet(first.id.as_str()),
        BodyKind::Solid | BodyKind::Wire => Shared::No,
        BodyKind::General => Shared::Unknown,
    }
}

fn pieces(topology: &StateTopology<'_>, sheet: &str, cut: &BTreeSet<&str>) -> usize {
    let faces: Vec<&str> = topology
        .faces
        .keys()
        .copied()
        .filter(|face| {
            topology
                .face_body(face)
                .is_some_and(|body| body.id.as_str() == sheet)
        })
        .collect();
    let slot: BTreeMap<&str, usize> = faces.iter().enumerate().map(|(at, f)| (*f, at)).collect();
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    for (edge, beside) in &topology.edge_faces {
        if cut.contains(edge) {
            continue;
        }
        let slots: Vec<usize> = beside
            .iter()
            .filter_map(|face| slot.get(face).copied())
            .collect();
        for pair in slots.windows(2) {
            disjoint_set::union(&mut parent, pair[1], pair[0]);
        }
    }
    (0..faces.len())
        .filter(|&at| disjoint_set::root(&mut parent, at) == at)
        .count()
}

mod apart;
mod chains;
mod operands;

#[cfg(test)]
mod tests;

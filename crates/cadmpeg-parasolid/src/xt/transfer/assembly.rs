// SPDX-License-Identifier: Apache-2.0
//! ASSEMBLY, INSTANCE, and TRANSFORM records and their product structure.
//!
//! [`stream_assembly`] reads the part records of one framed stream by their
//! schema field names. [`attach_assembly`] states them as neutral product
//! definitions and occurrences: each unreferenced ASSEMBLY places one root
//! occurrence, and each INSTANCE places its BODY or ASSEMBLY part inside the
//! occurrence of its owning assembly by its TRANSFORM. An unreferenced
//! ASSEMBLY whose INSTANCEs each place a BODY by the identity, each BODY
//! placed by no other INSTANCE, is one root part that holds those bodies. An
//! unreferenced ASSEMBLY whose one INSTANCE places its part by a TRANSFORM is
//! the root occurrence of that part at that placement. The leading INSTANCEs
//! of any other ASSEMBLY that each place a BODY by the identity, each BODY
//! placed by no other INSTANCE, state bodies of that ASSEMBLY's part. The
//! pass returns one [`AssemblyIssue`] for each INSTANCE it does not place, for
//! each transform component it keeps under an assumption, and for each
//! ASSEMBLY it reads by one of these three assumptions.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::scalar::Magnification;
use cadmpeg_ir::transform::Transform;

use crate::records::primary::Node;
use crate::records::{PrimaryRead, PrimaryRecords};
use crate::xt::identity::{XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};

/// The ASSEMBLY node type.
const ASSEMBLY: u16 = 10;
/// The INSTANCE node type.
const INSTANCE: u16 = 11;
/// The BODY node type.
const BODY: u16 = 12;
/// The TRANSFORM node type.
const TRANSFORM: u16 = 100;
/// The encoded null node pointer.
const NULL_XMT: u32 = 1;
/// The INSTANCE type that places its part.
const POSITIVE_INSTANCE: u8 = 1;
/// The TRANSFORM scale of a placement without scaling.
const UNIT_SCALE: f64 = 1.0;
/// Model-space millimetres per Parasolid metre.
const MILLIMETRES_PER_METRE: f64 = Magnification::MILLIMETERS_PER_METER.get();

/// The node types this pass transfers.
pub const TRANSFERRED_FAMILIES: [u16; 2] = [ASSEMBLY, INSTANCE];

/// One ASSEMBLY record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AssemblyFact {
    /// Stream-local identity.
    pub(crate) xmt: u32,
    /// Byte offset of the record.
    pub(crate) pos: usize,
    /// INSTANCE identities of the `sub_instance` chain, in chain order.
    pub(crate) chain: Vec<u32>,
}

/// One INSTANCE record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstanceFact {
    /// Stream-local identity.
    pub(crate) xmt: u32,
    /// Byte offset of the record.
    pub(crate) pos: usize,
    /// The `type` byte.
    pub(crate) kind: Option<u8>,
    /// The `part` pointer; `None` when the field is null or unreadable.
    pub(crate) part: Option<u32>,
    /// The `transform` pointer; `None` when the field is null.
    pub(crate) transform: Option<u32>,
    /// The `assembly` pointer; `None` when the field is null or unreadable.
    pub(crate) assembly: Option<u32>,
}

/// One TRANSFORM record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TransformFact {
    /// Row-major rotation matrix.
    pub(crate) rotation: [f64; 9],
    /// Translation in Parasolid metres.
    pub(crate) translation: [f64; 3],
    /// Uniform scale.
    pub(crate) scale: f64,
    /// Perspective vector; `None` when it is the null vector or zero.
    pub(crate) perspective: Option<[f64; 3]>,
}

/// The part records of one transmit stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamAssembly {
    /// Global ordinal of the stream.
    pub(crate) ordinal: usize,
    /// ASSEMBLY records in stream order.
    pub(crate) assemblies: Vec<AssemblyFact>,
    /// INSTANCE records in stream order.
    pub(crate) instances: Vec<InstanceFact>,
    /// TRANSFORM records by identity, or the cause a record states no transform.
    pub(crate) transforms: BTreeMap<u32, Result<TransformFact, &'static str>>,
    /// BODY identities.
    pub(crate) bodies: BTreeSet<u32>,
}

/// Why one INSTANCE places no occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnplacedCause {
    /// The `part` pointer is null.
    PartNull,
    /// The `part` pointer names neither a BODY nor an ASSEMBLY.
    PartUnresolved(u32),
    /// The `part` BODY has no neutral body.
    BodyNotTransferred(u32),
    /// The `transform` pointer names no TRANSFORM record.
    TransformUnresolved(u32),
    /// The TRANSFORM record states no finite affine placement.
    TransformRefused(&'static str),
    /// The `assembly` pointer names no placed ASSEMBLY.
    AssemblyUnreached,
    /// The `part` ASSEMBLY already encloses the instance.
    Cycle(u32),
    /// The occurrence path reaches the decode recursion limit.
    DepthLimit,
}

/// A transform or instance value an occurrence keeps under an assumption.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AssumedCause {
    /// The TRANSFORM scale is not one; the occurrence applies `scale · R · p + t`.
    Scale(f64),
    /// The TRANSFORM perspective vector is set; the occurrence keeps the
    /// affine part.
    Perspective([f64; 3]),
    /// The INSTANCE `type` is not one; the occurrence places the part.
    InstanceType(u8),
}

/// The assumed reading of an unreferenced ASSEMBLY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootReading {
    /// Its INSTANCEs each place a distinct BODY by the identity; the assembly
    /// reads as a root part that holds those bodies.
    Part,
    /// Its INSTANCE places its part by a TRANSFORM; the assembly reads as the
    /// root occurrence of that part at that placement.
    Placement,
}

/// One assembly transfer decision.
#[derive(Debug, Clone, PartialEq)]
pub enum AssemblyIssue {
    /// The leading INSTANCEs of an ASSEMBLY each place a BODY by the identity,
    /// each BODY placed by no other INSTANCE; the bodies read as bodies of the
    /// ASSEMBLY's part.
    PartBodiesAssumed {
        /// Global ordinal of the stream.
        stream: usize,
        /// Byte offset of the ASSEMBLY record.
        offset: usize,
        /// The INSTANCEs that read as part bodies.
        instances: usize,
    },
    /// An unreferenced ASSEMBLY with one INSTANCE reads under an assumption.
    RootAssumed {
        /// Global ordinal of the stream.
        stream: usize,
        /// Byte offset of the ASSEMBLY record.
        offset: usize,
        /// The assumed reading.
        reading: RootReading,
    },
    /// An INSTANCE places no occurrence.
    Unplaced {
        /// Global ordinal of the stream.
        stream: usize,
        /// Byte offset of the INSTANCE record.
        offset: usize,
        /// Why no occurrence is placed.
        cause: UnplacedCause,
    },
    /// An INSTANCE placement keeps a value under an assumption.
    Assumed {
        /// Global ordinal of the stream.
        stream: usize,
        /// Byte offset of the INSTANCE record.
        offset: usize,
        /// The assumed value.
        cause: AssumedCause,
    },
}

/// Reads the ASSEMBLY, INSTANCE, TRANSFORM, and BODY records of one stream.
///
/// A stream whose schema names no established base states no named field, so
/// its part records stay unread.
#[must_use]
pub fn stream_assembly(source: &[u8], ordinal: usize) -> StreamAssembly {
    let mut out = StreamAssembly {
        ordinal,
        ..StreamAssembly::default()
    };
    let Ok(PrimaryRead::Framed(primary)) = PrimaryRecords::read_source(source) else {
        return out;
    };
    let mut next_in_part = BTreeMap::new();
    let mut heads = Vec::new();
    for node in primary.nodes() {
        match node.kind() {
            ASSEMBLY => heads.push((
                node.index(),
                node.range().start,
                non_null(node.pointer("sub_instance")),
            )),
            INSTANCE => {
                if let Some(next) = non_null(node.pointer("next_in_part")) {
                    next_in_part.insert(node.index(), next);
                }
                out.instances.push(InstanceFact {
                    xmt: node.index(),
                    pos: node.range().start,
                    kind: node.byte("type"),
                    part: non_null(node.pointer("part")),
                    transform: non_null(node.pointer("transform")),
                    assembly: non_null(node.pointer("assembly")),
                });
            }
            TRANSFORM => {
                out.transforms.insert(node.index(), transform(&node));
            }
            BODY => {
                out.bodies.insert(node.index());
            }
            _ => {}
        }
    }
    let instances: BTreeSet<u32> = out.instances.iter().map(|instance| instance.xmt).collect();
    for (xmt, pos, head) in heads {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut cursor = head;
        while let Some(current) = cursor.filter(|current| instances.contains(current)) {
            if !seen.insert(current) {
                break;
            }
            chain.push(current);
            cursor = next_in_part.get(&current).copied();
        }
        out.assemblies.push(AssemblyFact { xmt, pos, chain });
    }
    out
}

/// A pointer value other than the null index.
fn non_null(pointer: Option<u32>) -> Option<u32> {
    pointer.filter(|value| *value != NULL_XMT)
}

/// Reads one TRANSFORM record.
fn transform(node: &Node<'_>) -> Result<TransformFact, &'static str> {
    let rotation = node
        .real_array::<9>("rotation_matrix")
        .ok_or("states no rotation matrix")?;
    let translation = node
        .vector("translation_vector")
        .ok_or("states no translation vector")?;
    let scale = node.real("scale").ok_or("states no scale")?;
    let perspective = match node.is_null_vector("perspective_vector") {
        Some(false) => node
            .vector("perspective_vector")
            .filter(|vector| vector.iter().any(|value| *value != 0.0)),
        Some(true) | None => None,
    };
    Ok(TransformFact {
        rotation,
        translation,
        scale,
        perspective,
    })
}

impl TransformFact {
    /// The neutral placement `scale · R · p + t`, with the translation in
    /// model millimetres.
    ///
    /// # Errors
    ///
    /// Returns the refusal cause when a coefficient is not finite or the
    /// scale is zero.
    pub(crate) fn placement(&self) -> Result<Transform, &'static str> {
        if !self.scale.is_finite() || self.scale == 0.0 {
            return Err("states a non-finite or zero scale");
        }
        let rows = std::array::from_fn(|index| {
            let [x, y, z] = [0, 1, 2].map(|column| self.scale * self.rotation[index * 3 + column]);
            [x, y, z, self.translation[index] * MILLIMETRES_PER_METRE]
        });
        Transform::affine(rows).ok_or("states a non-finite coefficient")
    }
}

/// The definitions and occurrences one stream's assembly pass mints.
struct Minted<'a> {
    scope: XtIdScope,
    profiles: XtProfiles<'a>,
    definitions: BTreeMap<u32, ProductDefinitionId>,
    positions: BTreeMap<ProductDefinitionId, usize>,
    root_id: Option<ProductDefinitionId>,
    body_ids: BTreeSet<BodyId>,
}

impl Minted<'_> {
    /// The definition of one part, minted on its first use.
    fn definition(
        &mut self,
        ir: &mut CadIr,
        xmt: u32,
        bodies: Vec<BodyId>,
        node: &str,
    ) -> Result<ProductDefinitionId, CodecError> {
        if let Some(id) = self.definitions.get(&xmt) {
            return Ok(id.clone());
        }
        let id: ProductDefinitionId = self
            .scope
            .id_from_display_kind(self.profiles.identity.kind(XtIdentityKind::Part), xmt)?;
        let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
        definition.kind = Some(ProductDefinitionKind::Part);
        definition.bodies = bodies;
        definition.native_ref = Some(self.native_ref(node, xmt)?);
        self.positions
            .entry(id.clone())
            .or_insert(ir.model.product_definitions.len());
        ir.model.product_definitions.push(definition);
        self.definitions.insert(xmt, id.clone());
        Ok(id)
    }

    /// The native identity of one part record.
    fn native_ref(&self, node: &str, xmt: u32) -> Result<Identity, CodecError> {
        self.scope
            .id_from_display_kind(&node.to_ascii_lowercase(), xmt)
    }

    /// The root definition of the decode, stated on its first use. It owns
    /// the root occurrences.
    fn root(&mut self, ir: &mut CadIr) -> Result<ProductDefinitionId, CodecError> {
        if let Some(id) = &self.root_id {
            return Ok(id.clone());
        }
        let id: ProductDefinitionId = self
            .scope
            .id_from_display_kind(self.profiles.identity.kind(XtIdentityKind::Part), "root")?;
        self.root_id = Some(id.clone());
        self.positions
            .entry(id.clone())
            .or_insert(ir.model.product_definitions.len());
        ir.model.product_definitions.push(ProductDefinition::root(
            id.clone(),
            ExternalDocument::default(),
        ));
        Ok(id)
    }
}

/// One assembly definition whose instances wait for placement.
struct Pending {
    assembly: u32,
    path: Vec<u32>,
}

/// States the part records of every stream as product definitions and
/// occurrences.
///
/// `decomposed` maps each replaced compound body to its derived region
/// bodies. `admitted` is the host's entity admission count; every placed
/// occurrence is charged against the decode budget.
///
/// # Errors
///
/// Returns [`CodecError`] when an identity cannot be minted or the entity
/// budget is exhausted.
pub fn attach_assembly(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    profiles: XtProfiles<'_>,
    streams: Vec<StreamAssembly>,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
    admitted: &mut u64,
) -> Result<Vec<AssemblyIssue>, CodecError> {
    let mut issues = Vec::new();
    for stream in streams {
        attach_stream(
            ctx,
            ir,
            profiles,
            &stream,
            decomposed,
            admitted,
            &mut issues,
        )?;
    }
    Ok(issues)
}

fn attach_stream(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    profiles: XtProfiles<'_>,
    stream: &StreamAssembly,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
    admitted: &mut u64,
    issues: &mut Vec<AssemblyIssue>,
) -> Result<(), CodecError> {
    if stream.instances.is_empty() && stream.assemblies.is_empty() {
        return Ok(());
    }
    let ordinal = stream.ordinal;
    let mut minted = Minted {
        scope: profiles.identity.scope(XtScopeRole::Stream(ordinal))?,
        profiles,
        definitions: BTreeMap::new(),
        positions: ir
            .model
            .product_definitions
            .iter()
            .enumerate()
            .rev()
            .map(|(i, d)| (d.id.clone(), i))
            .collect(),
        root_id: ir
            .model
            .product_definitions
            .iter()
            .find(|d| d.is_root())
            .map(|d| d.id.clone()),
        body_ids: ir.geometry.bodies.iter().map(|b| b.id.clone()).collect(),
    };
    let assemblies: BTreeSet<u32> = stream.assemblies.iter().map(|row| row.xmt).collect();
    let referenced: BTreeSet<u32> = stream
        .instances
        .iter()
        .filter_map(|instance| instance.part)
        .collect();
    let mut children: BTreeMap<u32, Vec<&InstanceFact>> = BTreeMap::new();
    let by_xmt: BTreeMap<u32, &InstanceFact> = stream
        .instances
        .iter()
        .map(|instance| (instance.xmt, instance))
        .collect();
    for assembly in &stream.assemblies {
        let rows = children.entry(assembly.xmt).or_default();
        for xmt in &assembly.chain {
            if let Some(instance) = by_xmt
                .get(xmt)
                .filter(|row| row.assembly == Some(assembly.xmt))
            {
                rows.push(instance);
            }
        }
    }
    for instance in &stream.instances {
        let Some(owner) = instance.assembly.filter(|owner| assemblies.contains(owner)) else {
            continue;
        };
        let rows = children.entry(owner).or_default();
        if !rows.iter().any(|row| row.xmt == instance.xmt) {
            rows.push(instance);
        }
    }
    let mut reported = BTreeSet::new();
    let mut report = |issues: &mut Vec<AssemblyIssue>, instance: &InstanceFact, cause| {
        if reported.insert(instance.xmt) {
            issues.push(AssemblyIssue::Unplaced {
                stream: ordinal,
                offset: instance.pos,
                cause,
            });
        }
    };
    let mut placed = BTreeSet::new();
    let mut assumed = BTreeSet::new();
    let mut pending = VecDeque::new();
    let mut expanded = BTreeSet::new();
    let mut part_uses = BTreeMap::<u32, usize>::new();
    for part in stream.instances.iter().filter_map(|instance| instance.part) {
        let count = part_uses.entry(part).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("XT part use count overflows"))?;
    }
    let mut part_bodies = BTreeMap::new();
    for assembly in &stream.assemblies {
        let rows = children.get(&assembly.xmt).map_or(&[][..], Vec::as_slice);
        let leading = leading_bodies(&minted, stream, rows, &part_uses, decomposed)?;
        part_bodies.insert(assembly.xmt, (assembly.pos, leading));
    }
    let owned = |xmt: u32| {
        part_bodies
            .get(&xmt)
            .map(|(_, leading)| leading.bodies.clone())
            .unwrap_or_default()
    };
    for assembly in &stream.assemblies {
        if referenced.contains(&assembly.xmt) {
            continue;
        }
        let rows = children.get(&assembly.xmt).map_or(&[][..], Vec::as_slice);
        let id: OccurrenceId = minted.scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::RootOccurrence),
            assembly.xmt,
        )?;
        let leading = part_bodies.get(&assembly.xmt).map(|(_, leading)| leading);
        let (definition, transform, nested) =
            match root_form(&minted, stream, rows, leading, decomposed)? {
                RootForm::Bodies(bodies) => {
                    placed.extend(rows.iter().map(|row| row.xmt));
                    issues.push(AssemblyIssue::RootAssumed {
                        stream: ordinal,
                        offset: assembly.pos,
                        reading: RootReading::Part,
                    });
                    (
                        minted.definition(ir, assembly.xmt, bodies, "ASSEMBLY")?,
                        Transform::identity(),
                        None,
                    )
                }
                RootForm::Placed {
                    instance,
                    part,
                    bodies,
                    transform,
                } => {
                    placed.insert(instance.xmt);
                    issues.push(AssemblyIssue::RootAssumed {
                        stream: ordinal,
                        offset: assembly.pos,
                        reading: RootReading::Placement,
                    });
                    if assumed.insert(instance.xmt) {
                        for cause in assumptions(instance, stream) {
                            issues.push(AssemblyIssue::Assumed {
                                stream: ordinal,
                                offset: instance.pos,
                                cause,
                            });
                        }
                    }
                    match bodies {
                        Some(bodies) => (
                            minted.definition(ir, part, bodies, "BODY")?,
                            transform,
                            None,
                        ),
                        None => (
                            minted.definition(ir, part, owned(part), "ASSEMBLY")?,
                            transform,
                            Some((part, vec![assembly.xmt, part])),
                        ),
                    }
                }
                RootForm::Assembly => (
                    minted.definition(ir, assembly.xmt, owned(assembly.xmt), "ASSEMBLY")?,
                    Transform::identity(),
                    Some((assembly.xmt, vec![assembly.xmt])),
                ),
            };
        let root = minted.root(ir)?;
        let mut occurrence = Occurrence::new(id, definition, Some(transform));
        occurrence.native_ref = Some(minted.native_ref("ASSEMBLY", assembly.xmt)?);
        push_occurrence(&minted, ctx, ir, admitted, &root, occurrence)?;
        if let Some((assembly, path)) = nested {
            if expanded.insert(assembly) {
                pending.push_back(Pending { assembly, path });
            }
        }
    }
    let depth_limit = ctx.policy().limits.max_recursion_depth;
    let mut charged = BTreeSet::new();
    while let Some(parent) = pending.pop_front() {
        let owner = minted.definition(ir, parent.assembly, owned(parent.assembly), "ASSEMBLY")?;
        let rows = children
            .get(&parent.assembly)
            .map_or(&[][..], Vec::as_slice);
        let (offset, held) = part_bodies
            .get(&parent.assembly)
            .map_or((0, 0), |(offset, leading)| (*offset, leading.instances));
        let (held_rows, placed_rows) = rows.split_at(held.min(rows.len()));
        placed.extend(held_rows.iter().map(|row| row.xmt));
        if held > 0 && charged.insert(parent.assembly) {
            issues.push(AssemblyIssue::PartBodiesAssumed {
                stream: ordinal,
                offset,
                instances: held,
            });
        }
        for instance in placed_rows {
            let Some(part) = instance.part else {
                report(issues, instance, UnplacedCause::PartNull);
                continue;
            };
            let transform = match instance.transform {
                None => Ok(Transform::identity()),
                Some(xmt) => match stream.transforms.get(&xmt) {
                    None => Err(UnplacedCause::TransformUnresolved(xmt)),
                    Some(Err(cause)) => Err(UnplacedCause::TransformRefused(cause)),
                    Some(Ok(fact)) => fact.placement().map_err(UnplacedCause::TransformRefused),
                },
            };
            let transform = match transform {
                Ok(transform) => transform,
                Err(cause) => {
                    report(issues, instance, cause);
                    continue;
                }
            };
            let (definition, nested) = if assemblies.contains(&part) {
                if parent.path.contains(&part) {
                    report(issues, instance, UnplacedCause::Cycle(part));
                    continue;
                }
                if u64_from_index(parent.path.len()) >= depth_limit {
                    report(issues, instance, UnplacedCause::DepthLimit);
                    continue;
                }
                (minted.definition(ir, part, owned(part), "ASSEMBLY")?, true)
            } else if stream.bodies.contains(&part) {
                let bodies = neutral_bodies(&minted, part, decomposed)?;
                if bodies.is_empty() {
                    report(issues, instance, UnplacedCause::BodyNotTransferred(part));
                    continue;
                }
                (minted.definition(ir, part, bodies, "BODY")?, false)
            } else {
                report(issues, instance, UnplacedCause::PartUnresolved(part));
                continue;
            };
            if assumed.insert(instance.xmt) {
                for cause in assumptions(instance, stream) {
                    issues.push(AssemblyIssue::Assumed {
                        stream: ordinal,
                        offset: instance.pos,
                        cause,
                    });
                }
            }
            let id: OccurrenceId = minted.scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::Instance),
                instance.xmt,
            )?;
            let mut occurrence = Occurrence::new(id, definition, Some(transform));
            occurrence.native_ref = Some(minted.native_ref("INSTANCE", instance.xmt)?);
            push_occurrence(&minted, ctx, ir, admitted, &owner, occurrence)?;
            placed.insert(instance.xmt);
            if nested && expanded.insert(part) {
                let mut path = parent.path.clone();
                path.push(part);
                pending.push_back(Pending {
                    assembly: part,
                    path,
                });
            }
        }
    }
    for instance in &stream.instances {
        if !placed.contains(&instance.xmt) {
            report(issues, instance, UnplacedCause::AssemblyUnreached);
        }
    }
    Ok(())
}

/// The occurrence one unreferenced ASSEMBLY states.
enum RootForm<'a> {
    /// A root occurrence of the assembly that places its instances.
    Assembly,
    /// A root occurrence of one part that holds the bodies of its BODYs.
    Bodies(Vec<BodyId>),
    /// A root occurrence of the part that the assembly's one INSTANCE places,
    /// at that INSTANCE's placement.
    Placed {
        instance: &'a InstanceFact,
        part: u32,
        /// The neutral bodies of a BODY part; `None` for an ASSEMBLY part.
        bodies: Option<Vec<BodyId>>,
        transform: Transform,
    },
}

/// The occurrence form of one unreferenced ASSEMBLY with these instances.
fn root_form<'a>(
    minted: &Minted<'_>,
    stream: &StreamAssembly,
    rows: &[&'a InstanceFact],
    leading: Option<&LeadingBodies>,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<RootForm<'a>, CodecError> {
    let positive = |row: &InstanceFact| row.kind == Some(POSITIVE_INSTANCE);
    if let [row] = rows {
        if let (true, Some(part), Some(xmt)) = (positive(row), row.part, row.transform) {
            if let Some(Ok(Ok(transform))) = stream
                .transforms
                .get(&xmt)
                .map(|fact| fact.as_ref().map(TransformFact::placement))
            {
                let bodies = if stream.bodies.contains(&part) {
                    let bodies = neutral_bodies(minted, part, decomposed)?;
                    (!bodies.is_empty()).then_some(Some(bodies))
                } else {
                    stream
                        .assemblies
                        .iter()
                        .any(|assembly| assembly.xmt == part)
                        .then_some(None)
                };
                if let Some(bodies) = bodies {
                    return Ok(RootForm::Placed {
                        instance: row,
                        part,
                        bodies,
                        transform,
                    });
                }
            }
        }
    }
    match leading {
        Some(leading) if !rows.is_empty() && leading.instances == rows.len() => {
            Ok(RootForm::Bodies(leading.bodies.clone()))
        }
        _ => Ok(RootForm::Assembly),
    }
}

/// The bodies that the leading INSTANCEs of one ASSEMBLY state for its part.
#[derive(Debug, Default)]
struct LeadingBodies {
    /// The leading INSTANCEs that each place a BODY by the identity, each BODY
    /// placed by no other INSTANCE.
    instances: usize,
    /// The neutral bodies of those BODYs, in chain order.
    bodies: Vec<BodyId>,
}

/// The leading INSTANCEs of one ASSEMBLY chain that state bodies of its part.
fn leading_bodies(
    minted: &Minted<'_>,
    stream: &StreamAssembly,
    rows: &[&InstanceFact],
    part_uses: &BTreeMap<u32, usize>,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<LeadingBodies, CodecError> {
    let mut leading = LeadingBodies::default();
    for row in rows {
        let Some(part) = row.part.filter(|part| {
            row.kind == Some(POSITIVE_INSTANCE)
                && row.transform.is_none()
                && stream.bodies.contains(part)
                && part_uses.get(part) == Some(&1)
        }) else {
            break;
        };
        let bodies = neutral_bodies(minted, part, decomposed)?;
        if bodies.is_empty() {
            break;
        }
        leading.instances += 1;
        leading.bodies.extend(bodies);
    }
    Ok(leading)
}

/// The assumptions one placed INSTANCE carries.
fn assumptions(instance: &InstanceFact, stream: &StreamAssembly) -> Vec<AssumedCause> {
    let mut out = Vec::new();
    if let Some(kind) = instance.kind.filter(|kind| *kind != POSITIVE_INSTANCE) {
        out.push(AssumedCause::InstanceType(kind));
    }
    if let Some(Ok(fact)) = instance
        .transform
        .and_then(|xmt| stream.transforms.get(&xmt))
    {
        if fact.scale != UNIT_SCALE {
            out.push(AssumedCause::Scale(fact.scale));
        }
        if let Some(perspective) = fact.perspective {
            out.push(AssumedCause::Perspective(perspective));
        }
    }
    out
}

/// The neutral bodies one BODY record projects to.
fn neutral_bodies(
    minted: &Minted<'_>,
    body_xmt: u32,
    decomposed: &BTreeMap<BodyId, Vec<BodyId>>,
) -> Result<Vec<BodyId>, CodecError> {
    let id: BodyId = minted.scope.id_from_display_kind(
        minted.profiles.identity.kind(XtIdentityKind::Body),
        body_xmt,
    )?;
    if let Some(derived) = decomposed.get(&id) {
        return Ok(derived.clone());
    }
    Ok(if minted.body_ids.contains(&id) {
        vec![id]
    } else {
        Vec::new()
    })
}

/// Appends one occurrence to the occurrences of `owner` and charges it
/// against the entity budget.
fn push_occurrence(
    minted: &Minted<'_>,
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    admitted: &mut u64,
    owner: &ProductDefinitionId,
    occurrence: Occurrence,
) -> Result<(), CodecError> {
    let definition = minted
        .positions
        .get(owner)
        .and_then(|&i| ir.model.product_definitions.get_mut(i))
        .ok_or_else(|| CodecError::malformed("XT occurrence owner is not a definition"))?;
    definition.occurrences.push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
    ctx.admit_entities(
        u64_from_index(ir.model.entity_count()),
        admitted,
        "admit XT assembly occurrences",
    )
}

#[cfg(test)]
mod tests;

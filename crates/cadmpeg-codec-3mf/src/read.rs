// SPDX-License-Identifier: Apache-2.0
//! 3MF core packages, with the component paths of the production extension.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::{ArchiveSnapshot, PackageEvidence};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use crate::dialect::registry_ids::ID_3MF_CORE;
use cadmpeg_mesh::{
    malformed, number, probe, stated_name, Mesh, MeshLossCode, ReadFile, MAX_NESTING,
};

const DEFAULT_MODEL: &str = "3D/3dmodel.model";
const MODEL_RELATIONSHIP: &str = "/3dmodel";
// resource-cap: MAX_INSTANCES = 2
const MAX_INSTANCES: usize = 1 << 16;

pub(crate) fn is_model_name(name: &str) -> bool {
    let name = name.trim_start_matches('/');
    name.len() > 3
        && name.is_char_boundary(3)
        && name[..3].eq_ignore_ascii_case("3D/")
        && std::path::Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("model"))
}

struct Component {
    path: Option<String>,
    object: String,
    transform: Transform,
}

#[derive(Default)]
struct Object {
    mesh: Mesh,
    components: Vec<Component>,
}

struct Item {
    path: Option<String>,
    object: String,
    transform: Transform,
}

struct Part {
    millimetres: f64,
    objects: BTreeMap<String, Object>,
    items: Vec<Item>,
}

fn unit(name: Option<&str>) -> Result<f64, CodecError> {
    Ok(match name.unwrap_or("millimeter") {
        "micron" => 0.001,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        other => return Err(malformed(format_args!("unknown 3MF unit {other}"))),
    })
}

fn transform(text: Option<&str>) -> Result<Transform, CodecError> {
    let Some(text) = text else {
        return Ok(Transform::identity());
    };
    let m: Vec<f64> = text
        .split_ascii_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(malformed)?;
    if m.len() != 12 {
        return Err(malformed("a 3MF transform does not state 12 numbers"));
    }
    Transform::affine([
        [m[0], m[3], m[6], m[9]],
        [m[1], m[4], m[7], m[10]],
        [m[2], m[5], m[8], m[11]],
    ])
    .ok_or_else(|| malformed("a 3MF transform is not finite"))
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
}

fn children<'a, 'i: 'a>(
    node: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn stated<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

fn required(node: Node<'_, '_>, name: &str) -> Result<String, CodecError> {
    stated(node, name).map(str::to_owned).ok_or_else(|| {
        malformed(format_args!(
            "a 3MF {} states no {name}",
            node.tag_name().name()
        ))
    })
}

fn read_mesh(node: Node<'_, '_>, mesh: &mut Mesh) -> Result<(), CodecError> {
    for vertex in child(node, "vertices")
        .into_iter()
        .flat_map(|list| children(list, "vertex"))
    {
        let axis = |name| {
            number(vertex.attribute(name).map(str::trim))
                .ok_or_else(|| malformed("a 3MF vertex states no three numbers"))
        };
        mesh.push_vertex(Point3::new(axis("x")?, axis("y")?, axis("z")?))?;
    }
    for triangle in child(node, "triangles")
        .into_iter()
        .flat_map(|list| children(list, "triangle"))
    {
        let corner = |name| {
            triangle
                .attribute(name)
                .and_then(|text| text.trim().parse().ok())
                .ok_or_else(|| malformed("a 3MF triangle states no three vertices"))
        };
        mesh.triangles
            .push([corner("v1")?, corner("v2")?, corner("v3")?]);
    }
    Ok(())
}

fn read_part(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Part, CodecError> {
    let text = std::str::from_utf8(bytes).map_err(malformed)?;
    let document = ctx.parse_xml(text, "3MF model part")?;
    let root = document.tree().root_element();
    let mut part = Part {
        millimetres: unit(root.attribute("unit"))?,
        objects: BTreeMap::new(),
        items: Vec::new(),
    };
    for node in child(root, "resources")
        .into_iter()
        .flat_map(|resources| children(resources, "object"))
    {
        if matches!(node.attribute("type"), Some("support" | "solidsupport")) {
            continue;
        }
        let mut object = Object {
            mesh: Mesh::named(node.attribute("name").and_then(stated_name)),
            components: Vec::new(),
        };
        if let Some(mesh) = child(node, "mesh") {
            read_mesh(mesh, &mut object.mesh)?;
        }
        for component in child(node, "components")
            .into_iter()
            .flat_map(|list| children(list, "component"))
        {
            object.components.push(Component {
                path: stated(component, "path").map(str::to_owned),
                object: required(component, "objectid")?,
                transform: transform(component.attribute("transform"))?,
            });
        }
        part.objects.insert(required(node, "id")?, object);
    }
    for item in child(root, "build")
        .into_iter()
        .flat_map(|build| children(build, "item"))
    {
        part.items.push(Item {
            path: stated(item, "path").map(str::to_owned),
            object: required(item, "objectid")?,
            transform: transform(item.attribute("transform"))?,
        });
    }
    Ok(part)
}

struct Package<'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    archive: ArchiveSnapshot<'a>,
    parts: BTreeMap<String, Part>,
}

impl Package<'_, '_> {
    fn member(&self, path: &str) -> Option<String> {
        let path = path.trim_start_matches('/');
        self.archive
            .entries()
            .iter()
            .map(|entry| &entry.name)
            .find(|name| name.trim_start_matches('/').eq_ignore_ascii_case(path))
            .cloned()
    }

    fn root(&self) -> Result<String, CodecError> {
        if let Some(name) = self.member("_rels/.rels") {
            let bytes = self.archive.open_owned(self.ctx, &name)?;
            let text = std::str::from_utf8(&bytes).map_err(malformed)?;
            let document = self.ctx.parse_xml(text, "3MF relationships")?;
            let target = document
                .tree()
                .root_element()
                .children()
                .filter(|node| {
                    node.attribute("Type")
                        .is_some_and(|kind| kind.ends_with(MODEL_RELATIONSHIP))
                })
                .find_map(|node| node.attribute("Target"));
            if let Some(member) = target.and_then(|target| self.member(target)) {
                return Ok(member);
            }
        }
        self.member(DEFAULT_MODEL)
            .or_else(|| {
                self.archive
                    .entries()
                    .iter()
                    .map(|entry| entry.name.clone())
                    .find(|name| is_model_name(name))
            })
            .ok_or_else(|| CodecError::WrongFormat("the ZIP holds no 3MF model part".to_owned()))
    }

    fn load(&mut self, member: &str) -> Result<(), CodecError> {
        if !self.parts.contains_key(member) {
            let bytes = self.archive.open_owned(self.ctx, member)?;
            let part = read_part(self.ctx, &bytes)?;
            self.parts.insert(member.to_owned(), part);
        }
        Ok(())
    }
}

pub(crate) fn read(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<ReadFile, CodecError> {
    if !ArchiveSnapshot::starts_with_member(root.window())
        && !ArchiveSnapshot::has_footer(root.window())
    {
        return Err(CodecError::WrongFormat(
            "the file is not a 3MF package".to_owned(),
        ));
    }
    let mut package = Package {
        ctx,
        archive: ArchiveSnapshot::new(ctx, root)?,
        parts: BTreeMap::new(),
    };
    let main = package.root()?;
    package.load(&main)?;
    let part = &package.parts[&main];
    let millimetres = part.millimetres;
    let scale = Transform::affine([
        [millimetres, 0.0, 0.0, 0.0],
        [0.0, millimetres, 0.0, 0.0],
        [0.0, 0.0, millimetres, 0.0],
    ])
    .ok_or_else(|| malformed("the 3MF unit is not finite"))?;
    let mut pending: Vec<(String, String, Transform, usize, Option<String>)> = part
        .items
        .iter()
        .rev()
        .map(|item| {
            let member = item.path.as_deref().and_then(|path| package.member(path));
            (
                member.unwrap_or_else(|| main.clone()),
                item.object.clone(),
                item.transform,
                0,
                None,
            )
        })
        .collect();
    let mut file = ReadFile::new(ID_3MF_CORE);
    let deep = || malformed("the 3MF components nest too deeply");
    let mut placed = 0_usize;
    let mut absent = 0_usize;
    while let Some((member, id, placement, depth, above)) = pending.pop() {
        placed = placed.checked_add(1).ok_or_else(deep)?;
        if depth > MAX_NESTING || placed > MAX_INSTANCES {
            return Err(deep());
        }
        package.load(&member)?;
        let Some(object) = package.parts[&member].objects.get(&id) else {
            absent = absent.checked_add(1).ok_or_else(deep)?;
            continue;
        };
        let name = object.mesh.name.clone().or(above);
        if !object.mesh.triangles.is_empty() {
            let world = scale.compose(placement).map_err(malformed)?;
            let mut mesh = object
                .mesh
                .placed(world)
                .ok_or_else(|| malformed("a 3MF placement leaves the finite range"))?;
            mesh.name.clone_from(&name);
            ctx.charge_entities(1, "placed 3MF object")?;
            file.meshes.push(mesh);
        }
        for component in object.components.iter().rev() {
            let target = match component.path.as_deref() {
                Some(path) => package.member(path).ok_or_else(|| {
                    malformed(format_args!("the 3MF package holds no member {path}"))
                })?,
                None => member.clone(),
            };
            pending.push((
                target,
                component.object.clone(),
                placement.compose(component.transform).map_err(malformed)?,
                depth.checked_add(1).ok_or_else(deep)?,
                name.clone(),
            ));
        }
    }
    if absent > 0 {
        file.losses
            .push(MeshLossCode::SourceFacetSkipped.note(format!(
                "{absent} 3MF build item(s) name an object that is absent or a support"
            )));
    }
    Ok(file)
}

pub(crate) fn confidence(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Confidence, CodecError> {
    let evidence = PackageEvidence::read(ctx, bytes, is_model_name, |start| {
        probe(start).windows(6).any(|window| window == b"<model")
    })?;
    Ok(match evidence {
        PackageEvidence::Signed => Confidence::High,
        PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
        PackageEvidence::Zip => Confidence::Low,
        PackageEvidence::None => Confidence::No,
    })
}

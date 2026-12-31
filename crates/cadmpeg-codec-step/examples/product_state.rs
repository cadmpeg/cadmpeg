// SPDX-License-Identifier: Apache-2.0
//! Times the resolution and the STEP write of a large assembly that is made
//! from many instances of a small one.
//!
//! `product_state INPUT.cadir.json SHAPE COUNT MODE`. `SHAPE` is `flat`,
//! `states` or `deep`; `MODE` is `load`, `path`, `stored`, `paths`, `current`,
//! `encode` or `clone`, which copies the input as it is.

use std::hint::black_box;
use std::time::Instant;

use cadmpeg_codec_step::StepCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

type Failure = Box<dyn std::error::Error>;

fn at(x: f64, y: f64) -> Result<Transform, Failure> {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]])
        .ok_or_else(|| "a placement".into())
}

fn definition(key: &str) -> Result<ProductDefinitionId, Failure> {
    Ok(ProductDefinitionId::mint(format!(
        "bench:product:definition#{key}"
    ))?)
}

fn occurrence(key: &str) -> Result<OccurrenceId, Failure> {
    Ok(OccurrenceId::mint(format!(
        "bench:product:occurrence#{key}"
    ))?)
}

/// The assembly of `ir` as a sub-assembly of a new root, `count` times or at
/// the bottom of `count` levels of two.
fn grown(mut ir: CadIr, shape: &str, count: usize) -> Result<CadIr, Failure> {
    let old = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|held| held.is_root())
        .ok_or("no root definition")?;
    let mut root = ProductDefinition {
        label: Some("root".into()),
        ..ProductDefinition::new(definition("root")?, old.storage.clone())
    };
    old.storage = Storage::Embedded;
    let pair = old.id.clone();
    let inner = old.occurrences.first().cloned().ok_or("no occurrence")?;
    ir.design.scopes.clear();
    if shape == "deep" {
        let mut below = pair;
        for level in 0..count {
            let mut held = Vec::new();
            for side in 0..2_u32 {
                let id = occurrence(&format!("{level}-{side}"))?;
                let reach = 200.0 * f64::from(side) * f64::from(1_u32 << level);
                (ir.model.occurrences).push(Occurrence::new(
                    id.clone(),
                    below.clone(),
                    Some(at(reach, 0.0)?),
                ));
                held.push(id);
            }
            if level + 1 == count {
                root.occurrences = held;
                break;
            }
            let id = definition(&format!("level-{level}"))?;
            ir.model.product_definitions.push(ProductDefinition {
                occurrences: held,
                ..ProductDefinition::new(id.clone(), Storage::Embedded)
            });
            below = id;
        }
    } else {
        let mut overrides = Overrides::default();
        for number in 0..u32::try_from(count)? {
            let id = occurrence(&number.to_string())?;
            let (x, y) = (
                200.0 * f64::from(number % 512),
                200.0 * f64::from(number / 512),
            );
            let mut placed = Occurrence::new(id.clone(), pair.clone(), Some(at(x, y)?));
            if shape == "states" {
                if number % 4 == 0 {
                    placed.overrides.push(NestedOverride {
                        transform: Some(at(0.0, 1.0 + f64::from(number))?),
                        ..NestedOverride::new([inner.clone()].into_iter().collect())
                    });
                }
                if number % 8 == 1 || number % 2 == 0 {
                    overrides.occurrences.insert(
                        id.clone(),
                        OccurrenceOverride {
                            suppressed: (number % 8 == 1).then_some(true),
                            transform: (number % 2 == 0).then_some(at(x, y + 50.0)?),
                            ..OccurrenceOverride::new()
                        },
                    );
                }
            }
            root.occurrences.push(id);
            ir.model.occurrences.push(placed);
        }
        if shape == "states" {
            let id = ConfigurationId::mint("bench:product:configuration#open")?;
            ir.design.configurations.push(DesignConfiguration::new(
                id.clone(),
                root.id.clone(),
                overrides,
            ));
            ir.design.scopes.push(DesignScope {
                active_configuration: Some(id),
                ..DesignScope::new(root.id.clone())
            });
        }
    }
    ir.model.product_definitions.push(root);
    ir.finalize();
    Ok(ir)
}

/// The occurrences of every instance, outer ones first.
fn every_path(ir: &CadIr) -> Vec<Vec<OccurrenceId>> {
    use std::collections::HashMap;
    let definitions: HashMap<_, _> = (ir.model.product_definitions.iter())
        .map(|held| (&held.id, held))
        .collect();
    let occurrences: HashMap<_, _> = (ir.model.occurrences.iter())
        .map(|held| (&held.id, held))
        .collect();
    let mut pending: Vec<Vec<OccurrenceId>> = (ir.model.product_definitions.iter())
        .filter(|held| held.is_root())
        .flat_map(|held| held.occurrences.iter().map(|id| vec![id.clone()]))
        .collect();
    let mut paths = Vec::new();
    while let Some(path) = pending.pop() {
        let below = (path.last())
            .and_then(|id| definitions.get(&occurrences.get(id)?.prototype))
            .map_or(&[][..], |held| &held.occurrences);
        pending.extend(below.iter().map(|id| {
            let mut path = path.clone();
            path.push(id.clone());
            path
        }));
        paths.push(path);
    }
    paths
}

/// A field of the process status, in KiB.
fn status(key: &str) -> Result<u32, Failure> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let line = (status.lines().find(|line| line.starts_with(key))).ok_or("no such field")?;
    Ok(line.split_whitespace().nth(1).ok_or("no value")?.parse()?)
}

fn timed<T>(what: &str, run: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    std::fs::write("/proc/self/clear_refs", "5")?;
    let before = status("VmRSS")?;
    let start = Instant::now();
    let made = run()?;
    let wall = start.elapsed();
    let peak = status("VmHWM")?;
    println!(
        "{what}\t{:.3} ms\trss before {:.1} MiB\tpeak above it {:.1} MiB",
        wall.as_secs_f64() * 1e3,
        f64::from(before) / 1024.0,
        f64::from(peak.saturating_sub(before)) / 1024.0
    );
    Ok(made)
}

// begin current
fn current(ir: &CadIr, path: &[OccurrenceId]) -> Result<(), Failure> {
    use cadmpeg_ir::queries::{Placement, Shows};
    let products = timed("build", || Ok(ir.current_products()))?;
    println!("entries\t{}", products.definitions.len());
    let ids: Vec<_> = path.iter().collect();
    timed("one path", || Ok(black_box(products.at(&ids)).is_some()))?;
    let count = timed("visit", || {
        let top = (products.definitions.len().checked_sub(1)).ok_or("no product")?;
        let mut pending = vec![(top, Transform::identity())];
        let mut count = 0_usize;
        while let Some((entry, place)) = pending.pop() {
            for held in &products.definitions[entry].occurrences {
                if let (Shows::Definition(child), Placement::At(step)) =
                    (held.shows, held.placement)
                {
                    count += 1;
                    pending.push((child, place.compose(step)?));
                }
            }
        }
        Ok(count)
    })?;
    println!("instances\t{count}");
    Ok(())
}
// end current

fn main() -> Result<(), Failure> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [input, shape, count, mode] = arguments.as_slice() else {
        return Err("usage: product_state INPUT.cadir.json SHAPE COUNT MODE".into());
    };
    let ir = CadIr::from_json(&std::fs::read_to_string(input)?)?;
    if mode == "clone" {
        timed("clone of the geometry", || {
            Ok(black_box(ir.geometry.clone()))
        })?;
        timed("clone of the document", || Ok(black_box(ir.clone())))?;
        timed("encode", || {
            Ok(StepCodec::default().plan(EncodeInput::new(&ir, None))?)
        })?;
        return Ok(());
    }
    let ir = grown(ir, shape, count.parse()?)?;
    println!(
        "input\t{shape} {count}\t{} definitions\t{} occurrences",
        ir.model.product_definitions.len(),
        ir.model.occurrences.len()
    );
    let paths = every_path(&ir);
    let last = paths
        .iter()
        .max_by_key(|path| path.len())
        .ok_or("no path")?;
    let resolve = |path: &[OccurrenceId]| -> Result<_, Failure> {
        let path: OccurrencePath = path.iter().cloned().collect();
        Ok(ir.resolved_occurrences(&path, None)?)
    };
    match mode.as_str() {
        "load" => {}
        "path" => {
            timed("one path", || resolve(last))?;
        }
        "stored" => {
            let placed = timed("visit", || {
                cadmpeg_ir::queries::placed::placed_instances(&ir, &mut |_| {})
                    .map_err(|failure| failure.refusal.message().into())
            })?;
            println!("instances\t{}", placed.len());
        }
        "paths" => {
            let held = timed("visit", || {
                let mut held = 0_usize;
                for path in &paths {
                    held += usize::from(black_box(resolve(path)?).is_some());
                }
                Ok(held)
            })?;
            println!("instances\t{held}");
        }
        "current" => current(&ir, last)?,
        "encode" => {
            let plan = timed("encode", || {
                Ok(StepCodec::default().plan(EncodeInput::new(&ir, None))?)
            })?;
            println!("losses\t{}", plan.report().losses.len());
            let mut out = Vec::new();
            plan.write_to(&mut out)?;
            println!("bytes\t{}", out.len());
        }
        _ => return Err("no such mode".into()),
    }
    Ok(())
}

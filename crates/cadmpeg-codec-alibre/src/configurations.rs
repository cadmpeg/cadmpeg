// SPDX-License-Identifier: Apache-2.0
//! The configurations of a component file, and the one that an inclusion names.
//!
//! Attribute 14 of a `DESIGNINCLUSION` is the name of a configuration of the
//! component. The component file lists its configurations and its active one:
//! a part at attributes 26 and 27 of `DESIGNPART`, an assembly at attributes
//! 25 and 26 of `DESIGNASSEMBLY` (`alibre.md` §5.2.3). A component decodes in
//! its active configuration, so an occurrence that names another one states
//! it.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::ids::ProductDefinitionId;

use crate::assembly::DEFAULT_CONFIGURATION;
use crate::part21::{Instance, Part21, Value};

/// The configurations that a component file states.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Configurations {
    /// The name of each configuration, in list order.
    names: Vec<String>,
    /// The name of the active configuration.
    active: Option<String>,
}

/// The configurations of a parsed `STEP_DATA` stream. `None` where the stream
/// has no root entity, or the root entity no list of configurations.
pub(crate) fn stated(part: &Part21) -> Option<Configurations> {
    let (root, list, active, entity) =
        part.instances
            .values()
            .find_map(|instance| match instance.name.as_str() {
                "DESIGNPART" => Some((instance, 26, 27, "DESIGNPARTCONFIGURATION")),
                "DESIGNASSEMBLY" => Some((instance, 25, 26, "DESIGNASSEMBLYCONFIGURATION")),
                _ => None,
            })?;
    let name = |id: u32| {
        part.of(id, entity)
            .and_then(|configuration| configuration.arg(0))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    Some(Configurations {
        names: root
            .arg(list)?
            .refs()?
            .into_iter()
            .filter_map(name)
            .collect(),
        active: root.arg(active).and_then(Value::as_ref).and_then(name),
    })
}

/// The configurations of a component definition of the assembly.
#[derive(Debug, Clone, Default)]
pub(crate) struct Component {
    /// What the file states, or `None` where its configurations do not read.
    stated: Option<Configurations>,
    /// The design configurations of the definition, with their names.
    local: Vec<(String, ConfigurationId)>,
}

impl Component {
    /// The configurations of `definition`, whose file states `stated`, among
    /// the `design` configurations of the assembly it merged into.
    pub(crate) fn new(
        stated: Option<Configurations>,
        definition: &ProductDefinitionId,
        design: &[DesignConfiguration],
    ) -> Self {
        Self {
            stated,
            local: design
                .iter()
                .filter(|configuration| configuration.scope == *definition)
                .filter_map(|configuration| {
                    let name = configuration.name.as_ref()?;
                    Some((name.as_str().to_owned(), configuration.id.clone()))
                })
                .collect(),
        }
    }

    /// The design configuration of the name `name`, where one alone has it.
    fn local(&self, name: &str) -> Option<&ConfigurationId> {
        let mut found = self.local.iter().filter(|(stored, _)| stored == name);
        match (found.next(), found.next()) {
            (Some((_, id)), None) => Some(id),
            _ => None,
        }
    }
}

/// The configuration that an occurrence states for the name `name` of its
/// inclusion: none where the component `file` decodes in that configuration,
/// and the reason where the decode cannot state it. `component` is `None` for
/// a component that did not decode.
pub(crate) fn used(
    component: Option<&Component>,
    file: &str,
    name: &str,
) -> Result<Option<ConfigurationRef>, String> {
    let Some(component) = component else {
        // Every document has the default name at first, and an external
        // component states no other to compare with.
        return Ok((name != DEFAULT_CONFIGURATION)
            .then(|| NonBlankString::new(name).map(ConfigurationRef::Named))
            .flatten());
    };
    let Some(active) = component
        .stated
        .as_ref()
        .and_then(|stated| stated.active.as_deref())
    else {
        return if name == DEFAULT_CONFIGURATION {
            Ok(None)
        } else {
            Err(format!(
                "{name:?} of {file}, whose active configuration does not read"
            ))
        };
    };
    if active == name {
        return Ok(None);
    }
    if let Some(id) = component.local(name) {
        return Ok(Some(ConfigurationRef::Local(id.clone())));
    }
    let listed = component
        .stated
        .as_ref()
        .is_some_and(|stated| stated.names.iter().any(|stored| stored == name));
    Err(if listed {
        format!("{name:?} of {file}, which decodes in its active configuration {active:?}")
    } else {
        format!("{name:?}, which {file} does not hold; its active configuration is {active:?}")
    })
}

/// The attributes of a `DESIGNASSEMBLYCONFIGURATION` that state another value
/// than the public files do and that the decode does not map. Attribute 5 is 1
/// in the files without a constraint and 2 in the files with one.
pub(crate) fn unmapped(record: &Instance) -> Vec<usize> {
    let integers: [(usize, &[i64]); 6] = [
        (2, &[0]),
        (3, &[2]),
        (4, &[3326]),
        (5, &[1, 2]),
        (6, &[-1]),
        (7, &[-1]),
    ];
    let odd = integers.into_iter().filter_map(|(index, usual)| {
        let value = record.arg(index)?;
        let holds = value.as_int().is_some_and(|value| usual.contains(&value));
        (!holds).then_some(index)
    });
    // Attributes 8, 9 and 27 are the lists that the reader maps.
    let filled = (10..record.args.len()).filter(|index| {
        *index != 27
            && record.arg(*index).is_some_and(|value| match value {
                Value::Null => false,
                Value::Str(text) => !text.is_empty(),
                Value::List(items) => !items.is_empty(),
                _ => true,
            })
    });
    odd.chain(filled).collect()
}

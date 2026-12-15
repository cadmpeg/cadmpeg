// SPDX-License-Identifier: Apache-2.0
//! Configuration documents bound to the records of a generated timeline.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::CadIr;

use super::frames::DesignRecords;
use super::parameters::ParameterPlan;
use super::roster::Context;
use crate::design_v11::configurations::rebase::Rebased;
use crate::design_v11::configurations::ActiveRows;
use crate::native::F3dNative;
use crate::records::configuration::table::ColumnTarget;
use crate::records::configuration::{DesignConfiguration, DesignConfigurationKind};
use crate::writer::generate::configuration_table::columns::Columns;
use crate::writer::generate::configuration_table::{self, read_back::Destination, Destinations};
use crate::writer::generate::{configuration_entry_names, DESIGN_FOLDER};

pub(super) const DESIGN_BULK: &str =
    "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

#[derive(Default)]
pub(in crate::writer::generate) struct Source {
    native: F3dNative,
    /// Original spellings survive reduction of the native Design stream.
    pub(in crate::writer::generate) expressions: BTreeMap<String, String>,
}

impl Source {
    pub(in crate::writer::generate) fn new(
        ctx: &DecodeContext<'_>,
        target: &CadIr,
    ) -> Result<Self, CodecError> {
        let Some(namespace) = target.native.namespace("f3d") else {
            return Ok(Self::default());
        };
        let documents: Vec<DesignConfiguration> =
            namespace.arena_as_for_decode(ctx, "design_configurations")?;
        let translated = target
            .design
            .parameters
            .iter()
            .filter_map(|parameter| {
                matches!(
                    parameter.definition,
                    ParameterDefinition::Expression(Expression::Neutral(_))
                )
                .then_some(parameter.native_ref.as_ref()?.as_str())
            })
            .collect::<BTreeSet<_>>();
        if documents.is_empty() && translated.is_empty() {
            return Ok(Self::default());
        }
        let mut direct = BTreeSet::new();
        let mut owned = BTreeSet::new();
        let mut scopes = BTreeSet::new();
        for column in documents
            .iter()
            .flat_map(DesignConfiguration::tables)
            .flat_map(|table| &table.columns)
        {
            match column.target {
                ColumnTarget::Parameter(index) => {
                    direct.insert(index);
                }
                ColumnTarget::OwnedParameter(index) => {
                    owned.insert(index);
                }
                ColumnTarget::Feature(index) => {
                    scopes.insert(index);
                }
                ColumnTarget::Property(_) => {}
            }
        }
        let mut native = F3dNative {
            design_parameters: if direct.is_empty() && owned.is_empty() && translated.is_empty() {
                Vec::new()
            } else {
                namespace.arena_as_for_decode(ctx, "design_parameters")?
            },
            design_parameter_owners: if owned.is_empty() {
                Vec::new()
            } else {
                namespace.arena_as_for_decode(ctx, "design_parameter_owners")?
            },
            design_parameter_scopes: if scopes.is_empty() {
                Vec::new()
            } else {
                namespace.arena_as_for_decode(ctx, "design_parameter_scopes")?
            },
            ..Default::default()
        };
        let expressions = native
            .design_parameters
            .iter()
            .filter(|record| translated.contains(record.id.as_str()))
            .map(|record| (record.id.clone(), record.expression().to_owned()))
            .collect();
        native.design_parameters.retain(|record| {
            direct.contains(&record.record_index)
                || record
                    .owner_record_index()
                    .is_some_and(|index| owned.contains(&index))
        });
        native
            .design_parameter_owners
            .retain(|record| owned.contains(&record.record_index()));
        native
            .design_parameter_scopes
            .retain(|record| scopes.contains(&record.record_index));
        Ok(Self {
            expressions,
            native: F3dNative {
                design_configurations: documents,
                design_parameters: native.design_parameters,
                design_parameter_owners: native.design_parameter_owners,
                design_parameter_scopes: native.design_parameter_scopes,
                ..Default::default()
            },
        })
    }
}

pub(in crate::writer::generate) struct Configurations {
    pub(in crate::writer::generate) members: Vec<(String, Vec<u8>)>,
    pub(in crate::writer::generate) destination: Option<Destination<'static>>,
}

pub(super) fn write(
    target: &CadIr,
    (source, rebased): (&Source, Option<&Rebased>),
    ctx: &mut Context<'_>,
    parameters: &ParameterPlan,
    records: &mut DesignRecords,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Configurations, CodecError> {
    let source = &source.native;
    if target.design.configurations.is_empty()
        && source.design_configurations.is_empty()
        && target
            .design
            .scopes
            .iter()
            .all(|scope| scope.active_configuration.is_none())
    {
        return Ok(Configurations {
            members: Vec::new(),
            destination: None,
        });
    }
    let mut documents = source.design_configurations.clone();
    let [table, rule] = ctx.configuration_basenames();
    for (basename, kind) in [
        (table, DesignConfigurationKind::Table),
        (rule, DesignConfigurationKind::Rule),
    ] {
        if !documents.iter().any(|document| document.kind() == kind) {
            documents.push(DesignConfiguration::try_new(
                format!("{DESIGN_FOLDER}/DesignConfigurationTable.BlobParts/{basename}"),
                kind,
                serde_json::Map::new(),
            )?);
        }
    }
    let destinations = Destinations {
        parameters: ctx.configuration_parameters(parameters),
        features: Some(ctx.configuration_features()),
    };
    let mut columns = Columns::new(source, &target.design);
    if let Some(rebased) = rebased {
        columns.rebase(rebased);
    }
    columns.place(&destinations.parameters);
    let decoded = columns.decoded(&documents)?;
    let mut stated = configuration_table::stated_rows(
        target,
        &decoded.configurations,
        &columns,
        &rebased
            .map(|rebased| rebased.parameters.keys().cloned().collect())
            .unwrap_or_default(),
        ActiveRows::Design,
        losses,
    );
    stated.place_expressions(target, &columns, &destinations.parameters, losses);
    let part_numbers = std::mem::take(&mut stated.part_numbers);
    let (written, plan) = configuration_table::generated(
        target,
        &documents,
        &decoded,
        &stated,
        &columns,
        &destinations,
        losses,
    )?;
    let names = configuration_entry_names(&written.documents);
    let mut placed = Vec::with_capacity(names.len());
    for (index, (document, (name, fault))) in written.documents.iter().zip(names).enumerate() {
        if let Some(fault) = fault {
            losses.extend(cadmpeg_ir::codec::write::value_unwritable(
                "F3D",
                &fault.reason(),
                [document.id()],
            ));
        }
        let payload = plan.payload(index, document);
        placed.push(DesignConfiguration::try_new(
            name,
            document.kind(),
            payload.into_owned(),
        )?);
    }
    let destination = Destination::synthesized(
        written,
        &columns,
        placed,
        &plan,
        part_numbers,
        &destinations,
        DESIGN_BULK,
    )?
    .into_owned();
    let mut members = Vec::with_capacity(destination.documents.len());
    let mut table_name = None;
    let mut rule_name = None;
    for document in &*destination.documents {
        let name = document.entry_name();
        let bytes =
            crate::records::configuration::encode_configuration_payload(name, document.payload())?;
        let relative = name
            .strip_prefix(DESIGN_FOLDER)
            .and_then(|name| name.strip_prefix('/'))
            .ok_or_else(|| {
                CodecError::Malformed(
                    "configuration entry is outside the generated design asset".into(),
                )
            })?;
        members.push((relative.to_owned(), bytes));
        let basename = name.rsplit('/').next().unwrap_or_default().to_owned();
        match document.kind() {
            DesignConfigurationKind::Table if table_name.is_none() => table_name = Some(basename),
            DesignConfigurationKind::Rule if rule_name.is_none() => rule_name = Some(basename),
            _ => {}
        }
    }
    ctx.configuration_names = table_name.zip(rule_name).map(|(table, rule)| [table, rule]);
    losses.extend(ctx.table.write_configuration_root(plan, records)?);
    Ok(Configurations {
        members,
        destination: Some(destination),
    })
}

// SPDX-License-Identifier: Apache-2.0
//! The help text of the command line.

use clap::{Command, CommandFactory};

/// Add the commands and arguments under `command` that `--help` shows without
/// a description.
fn undescribed(command: &Command, path: &str, found: &mut Vec<String>) {
    for argument in command.get_arguments() {
        let described = argument.get_help().is_some() || argument.get_long_help().is_some();
        if !argument.is_hide_set() && !described {
            found.push(format!("{path} {}", argument.get_id()));
        }
    }
    for subcommand in command.get_subcommands() {
        let path = format!("{path} {}", subcommand.get_name());
        if !subcommand.is_hide_set() && subcommand.get_about().is_none() {
            found.push(path.clone());
        }
        undescribed(subcommand, &path, found);
    }
}

/// clap takes the descriptions from the `///` lines of the argument types, so
/// a clean-up of comments can delete them.
#[test]
fn every_command_and_argument_has_a_description() {
    let mut command = crate::Cli::command();
    command.build();
    let mut found = Vec::new();
    undescribed(&command, "cadmpeg", &mut found);
    assert!(found.is_empty(), "no description: {found:#?}");
}

//! `cuju new`: scaffolds a pure-Clever Cuju application project.

use std::fs;
use std::path::PathBuf;

use crate::cli::NewArgs;
use crate::codegen::{
    CLEVER_TOOLCHAIN_VERSION, detect_cuju_repo_root, render_starter_clever_toml,
    render_starter_cuju_toml, render_starter_main_clvr_with_app_id,
};
use crate::error::CliError;
use crate::manifest::{default_app_id_for_name, sanitize_clever_package_name, validate_app_id};

/// Result summary for `cuju new`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSummary {
    pub project_directory: PathBuf,
    pub package_name: String,
    pub app_id: String,
    pub cuju_dependency_path: PathBuf,
}

/// Creates the project of a new Cuju app.
pub fn cmd_new(arguments: &NewArgs) -> Result<NewSummary, CliError> {
    validate_project_name(&arguments.name)?;

    let project_directory = arguments
        .directory
        .clone()
        .unwrap_or_else(|| PathBuf::from(&arguments.name));
    if project_directory.join("cuju.toml").exists()
        || project_directory.join("src").join("main.clvr").exists()
    {
        return Err(CliError::validation(format!(
            "target directory `{}` already contains a Cuju project",
            project_directory.display()
        )));
    }

    let app_id = match &arguments.app_id {
        Some(id) => {
            validate_app_id(id).map_err(CliError::validation)?;
            id.clone()
        }
        None => default_app_id_for_name(&arguments.name),
    };
    let package_name = sanitize_clever_package_name(&arguments.name);

    let cuju_dependency_path = match &arguments.cuju_path {
        Some(path) => fs::canonicalize(path).unwrap_or_else(|_| path.clone()),
        None => detect_cuju_repo_root().unwrap_or_else(|| PathBuf::from("../cuju")),
    };

    let summary = NewSummary {
        project_directory,
        package_name,
        app_id,
        cuju_dependency_path,
    };
    write_starter_project(&summary, &arguments.name)?;
    Ok(summary)
}

/// Rejects names that are not a single directory component or contain control characters.
fn validate_project_name(name: &str) -> Result<(), CliError> {
    if name.trim().is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(|character| character.is_control())
        || name == "."
        || name == ".."
    {
        return Err(CliError::validation(format!(
            "invalid project name `{name}`: must be a simple directory/app name without control characters"
        )));
    }
    Ok(())
}

/// Writes `clever-toolchain`, `clever.toml`, `cuju.toml`, `.gitignore`, `assets/.gitkeep`, and
/// `src/main.clvr`.
fn write_starter_project(project: &NewSummary, name: &str) -> Result<(), CliError> {
    let project_directory = &project.project_directory;
    fs::create_dir_all(project_directory.join("src")).map_err(|error| {
        CliError::io(
            format!("failed to create {}/src", project_directory.display()),
            error,
        )
    })?;
    fs::create_dir_all(project_directory.join("assets")).map_err(|error| {
        CliError::io(
            format!("failed to create {}/assets", project_directory.display()),
            error,
        )
    })?;

    fs::write(
        project_directory.join("clever-toolchain"),
        format!("{CLEVER_TOOLCHAIN_VERSION}\n"),
    )
    .map_err(|error| CliError::io("failed to write clever-toolchain", error))?;

    fs::write(
        project_directory.join("clever.toml"),
        render_starter_clever_toml(&project.package_name, &project.cuju_dependency_path),
    )
    .map_err(|error| CliError::io("failed to write clever.toml", error))?;

    fs::write(
        project_directory.join("cuju.toml"),
        render_starter_cuju_toml(name, &project.app_id),
    )
    .map_err(|error| CliError::io("failed to write cuju.toml", error))?;

    fs::write(project_directory.join(".gitignore"), "/.cuju/\n/dist/\n")
        .map_err(|error| CliError::io("failed to write .gitignore", error))?;

    fs::write(project_directory.join("assets").join(".gitkeep"), "")
        .map_err(|error| CliError::io("failed to write assets/.gitkeep", error))?;

    fs::write(
        project_directory.join("src").join("main.clvr"),
        render_starter_main_clvr_with_app_id(&project.package_name, name, &project.app_id, None),
    )
    .map_err(|error| CliError::io("failed to write src/main.clvr", error))?;
    Ok(())
}

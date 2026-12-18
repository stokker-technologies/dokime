/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Build and Bundle a Plugin Project

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    io::Write,
    path::{Path, PathBuf},
};

// Third Party Imports
use harmos_runtime::bundle::Identity;
use prost::Message;
use serde_json::Value;
use tempfile::NamedTempFile;

// Local Imports
use crate::{Result, error::Error, settings::Settings};
use dokime_runtime::PluginProcess;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(help = "Plugin Folder Containing dokime.toml")]
    folder: PathBuf,

    #[arg(long, help = "Bundle File to Write")]
    out: PathBuf,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, _endpoint: Option<String>, settings: Settings) -> Result<()> {
    // Build the Project and Freeze Its Own Description
    let project = super::project::prepare(&args.folder).await?;
    let mut process = PluginProcess::start(&project.root, false, &settings.placement()).await?;
    let description = process.describe().await;
    let closed = process.close().await;
    // A Plugin That Crashes While Describing Itself Fails Both; Its Exit and Standard Error Come From the Close.
    let mut description = match (description, closed) {
        (Ok(description), Ok(())) => description,
        (Err(described), Err(closed)) => return Err(Error::Invalid(format!("{described}\n{closed}"))),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => return Err(error.into()),
    };
    if description.id.is_empty() || description.declarations.is_none() {
        return Err("Bundle Plugin: Make the Plugin Describe Its Identity and Declarations".into());
    }
    let metadata = project.resolve_metadata(&description.version)?;
    let identity = Identity {
        name: description.id.clone(),
        version: metadata
            .version
            .as_deref()
            .ok_or("Bundle Plugin: Set plugin.version")?
            .parse()
            .map_err(|source| Error::Invalid(format!("Bundle Plugin: Set plugin.version or Describe a Valid Version: {source}")))?,
        description: String::new(),
        package: Default::default(),
    };
    let (identity, _) = project.resolve(identity)?;
    description.version = identity.version.to_string();
    let declarations = description.encode_to_vec();
    let bytes = dokime_packaging::bundle::create_project(&project, identity, Some(&declarations))?;
    let parent = args.out.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut output = NamedTempFile::new_in(parent)?;
    output.write_all(&bytes)?;
    output.flush()?;
    output.as_file().sync_all()?;
    inspect(output.path())?;
    output.persist_noclobber(&args.out)?;
    println!("{}", args.out.display());
    Ok(())
}

pub(super) fn inspect(path: &Path) -> Result<Value> {
    Ok(dokime_packaging::bundle::inspect(path)?)
}

/* === Private Functions === */

/* === Tests === */

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Inspect a Bundle or Running Plugin

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::PathBuf;

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, required_unless_present = "url", conflicts_with = "url", help = "Plugin Bundle File")]
    bundle: Option<PathBuf>,

    #[arg(long, required_unless_present = "bundle", help = "Address of a Running Remote Plugin")]
    url: Option<String>,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, _endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    if let Some(path) = args.bundle {
        let manifest = super::bundle::inspect(&path)?;
        if args.json {
            crate::output::line(serde_json::to_string(&manifest)?)?;
        } else {
            crate::output::line(format!(
                "{} {}",
                manifest["identity"]["name"].as_str().unwrap_or(""),
                manifest["identity"]["version"].as_str().unwrap_or("")
            ))?;
        }
        return Ok(());
    }
    // Use the Protocol Descriptor to Bind Describe Without a Second Wire Model
    let url = args.url.ok_or("Inspect Plugin: Supply --bundle or --url")?;
    let description = dokime_runtime::describe_plugin(&url, &settings.placement()).await?;
    if args.json {
        return crate::output::print(&description, true);
    }
    crate::output::line(format!("{}\t{}", description.id, description.version))?;
    Ok(())
}

/* === Private Functions === */

/* === Tests === */

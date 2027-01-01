/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    io::{self, IsTerminal},
    path::PathBuf,
    time::{Duration, Instant},
};

// Third Party Imports

// Local Imports
use crate::Result;
use dokime_packaging::installer::{Activity, Event, Observer, Step};

/* === Constants === */

const REDRAW_INTERVAL: Duration = Duration::from_millis(100);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
#[command(about = "Assemble Native Dokime Installers")]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
pub struct PackageArgs {
    #[arg(long, default_value = "installer.toml", help = "Installer Manifest")]
    manifest: PathBuf,

    #[arg(long, help = "Use This Local Distribution Folder Instead of Downloading the Release")]
    artifacts: Option<PathBuf>,

    #[arg(long = "plugin", value_name = "PATH", help = "Include an External Plugin Bundle or Plugin Archive; Repeat for Each Path")]
    plugins: Vec<PathBuf>,

    #[arg(long, default_value = "dist", help = "Output Folder")]
    output: PathBuf,

    #[arg(long, help = "Sign With the Manifest's Signing Configuration")]
    sign: bool,

    #[arg(long="format",value_delimiter=',',value_parser=["nsis","deb","rpm","dmg"], help = "Installer Formats to Build; Defaults to the Target's Formats")]
    formats: Vec<String>,

    #[arg(long, help = "Target Triple Overriding the Manifest")]
    target: Option<String>,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/// Terminals Redraw One Line for Running Work; Logs Get One Line When It Starts.
struct Progress {
    terminal: bool,
    width: usize,
    drawn: Option<Instant>,
}

/* === Enums === */

#[derive(clap::Subcommand)]
enum Command {
    /// Package an Installer From a Manifest.
    Package(PackageArgs),
}

/* === Traits === */

/* === Implementations === */

impl Progress {
    fn report(&mut self, event: Event) {
        match event {
            Event::Active(activity) => self.active(&activity),
            Event::Finished(step) => self.finished(&step),
        }
    }

    fn active(&mut self, activity: &Activity) {
        let line = format!("  {:<12}{}", format!("{:?}", activity.stage), activity.detail);
        let Some(transfer) = activity.transfer else {
            return if self.terminal { self.draw(&line) } else { eprintln!("{line}") };
        };
        let complete = transfer.total == Some(transfer.received);
        let due = self.drawn.is_none_or(|drawn| drawn.elapsed() >= REDRAW_INTERVAL);
        let sizable = transfer.total.is_none_or(|total| total >= 1_000_000);
        if self.terminal && sizable && (complete || due) {
            self.draw(&format!("{line} · {transfer}"));
            self.drawn = Some(Instant::now());
        }
    }

    fn finished(&mut self, step: &Step) {
        if self.width > 0 {
            self.draw("");
            eprint!("\r");
        }
        let stage = format!("{:?}", step.stage);
        if step.failed {
            eprint!("  {stage:<12}");
            return;
        }
        for (index, detail) in step.details.iter().enumerate() {
            let label = if index == 0 { stage.as_str() } else { "" };
            if index + 1 == step.details.len() {
                eprintln!("  {label:<12}{detail}    {:.1} s", step.duration.as_secs_f64());
            } else {
                eprintln!("  {label:<12}{detail}");
            }
        }
    }

    // Padding Erases the Previous Line Without Escape Sequences.
    fn draw(&mut self, line: &str) {
        eprint!("\r{line:<width$}", width = self.width);
        self.width = line.chars().count();
    }
}

/* === Public Functions === */

pub async fn run(args: Args) -> Result<()> {
    match args.command {
        Command::Package(args) => {
            let started = Instant::now();
            if !args.json {
                eprintln!("Dokime {}\n", env!("CARGO_PKG_VERSION"));
            }
            let formats = args
                .formats
                .iter()
                .map(|s| match s.as_str() {
                    "nsis" => dokime_packaging::installer::Format::Nsis,
                    "deb" => dokime_packaging::installer::Format::Deb,
                    "dmg" => dokime_packaging::installer::Format::Dmg,
                    _ => dokime_packaging::installer::Format::Rpm,
                })
                .collect();
            let options = dokime_packaging::installer::PackageOptions {
                command: |program| dokime_runtime::process::command(program),
                artifacts: args.artifacts,
                plugins: args.plugins,
                output: args.output,
                sign: args.sign,
                formats,
                target: args.target,
            };
            let mut progress = Progress {
                terminal: io::stderr().is_terminal(),
                width: 0,
                drawn: None,
            };
            let mut report = |event: Event| progress.report(event);
            let mut observer = if args.json { Observer::default() } else { Observer::new(&mut report) };
            let outputs = dokime_packaging::installer::package(&args.manifest, &options, &mut observer).await?;
            if args.json {
                crate::output::line(serde_json::to_string_pretty(&outputs)?)?;
            } else {
                for output in &outputs {
                    crate::output::line(output.display())?;
                }
                let noun = if outputs.len() == 1 { "Installer" } else { "Installers" };
                eprintln!("\nPackaged {} {noun} in {:.1} s", outputs.len(), started.elapsed().as_secs_f64());
            }
        }
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Installer {
        #[command(flatten)]
        args: Args,
    }

    #[test]
    fn plugin_flags_are_explicit_and_repeatable() {
        let parsed = Installer::try_parse_from(["installer", "package"]).unwrap();
        let Command::Package(args) = parsed.args.command;
        assert!(args.plugins.is_empty());

        let parsed =
            Installer::try_parse_from(["installer", "package", "--plugin", "plugin-host.dokime", "--plugin", "bench.dokime"]).unwrap();
        let Command::Package(args) = parsed.args.command;
        assert_eq!(args.plugins, [PathBuf::from("plugin-host.dokime"), PathBuf::from("bench.dokime")]);
        assert!(Installer::try_parse_from(["installer", "package", "--plugin"]).is_err());
    }
}

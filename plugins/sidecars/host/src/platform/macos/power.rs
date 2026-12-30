/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Energy Modes Through pmset

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

// Third Party Imports

// Local Imports
use crate::platform::command::{bounded_output, command};
use dokime::{Error, Result};

/* === Constants === */

const TIMEOUT: Duration = Duration::from_secs(5);

/// pmset Is a Process, so Collections Between Two Reads Reuse the Last Answer.
const REFRESH: Duration = Duration::from_secs(10);

/// The Plan Identifiers in the Order of pmset's powermode Values, With the Names System Settings Shows.
const MODES: [(&str, &str); 3] = [("automatic", "Automatic"), ("low_power", "Low Power"), ("high_power", "High Power")];

static LAST: Mutex<Option<(Instant, Option<usize>)>> = Mutex::new(None);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Energy Mode in Use as Plan Identifier and Name.
pub fn active_plan() -> Result<(String, Option<String>)> {
    let (_, mode) = read()?;
    let (id, name) = MODES[mode];
    Ok((id.into(), Some(name.into())))
}

/// The Name, Identifier, Mode and Performance Bias a Collection Records, Read at Most Every Ten Seconds.
pub fn recent_plan() -> Option<(&'static str, &'static str, &'static str, i64)> {
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let mode = match *last {
        Some((at, mode)) if at.elapsed() < REFRESH => mode,
        _ => {
            let mode = read().ok().map(|(_, mode)| mode);
            *last = Some((Instant::now(), mode));
            mode
        }
    }?;
    let (id, name) = MODES[mode];
    let (mode, bias) = [("balanced", 50), ("best_efficiency", 0), ("best_performance", 100)][mode];
    Some((name, id, mode, bias))
}

/// Set the Energy Mode for Every Power Source, Which Only an Administrator May.
pub fn set_plan(plan: &str) -> Result<()> {
    let (setting, _) = read()?;
    // Only Macs With High Power Mode Know powermode; the Others Switch Low Power Mode On or Off.
    let modes = if setting == "powermode" { &MODES[..] } else { &MODES[..2] };
    let choices = || modes.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(", ");
    let mode = modes
        .iter()
        .position(|(id, _)| *id == plan)
        .ok_or_else(|| Error::Invalid(format!("Set Power Plan: Choose an Energy Mode From {}", choices())))?;
    pmset(&["-a", setting, &mode.to_string()])?;
    Ok(())
}

/* === Private Functions === */

fn read() -> Result<(&'static str, usize)> {
    parse(&pmset(&["-g"])?)
        .ok_or_else(|| Error::Invalid("Read the Active Power Plan: pmset Lists No Energy Mode; This Mac Has None".into()))
}

/// The Setting Name and Mode in `pmset -g`; powermode Wins Because It Also Tells High Power Apart.
fn parse(output: &str) -> Option<(&'static str, usize)> {
    ["powermode", "lowpowermode"].into_iter().find_map(|setting| {
        let mode = output.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.next() == Some(setting)).then(|| fields.next()?.parse::<usize>().ok()).flatten()
        })?;
        (mode < MODES.len()).then_some((setting, mode))
    })
}

fn pmset(arguments: &[&str]) -> Result<String> {
    let mut command = command("/usr/bin/pmset");
    command.args(arguments);
    let output = bounded_output(command, TIMEOUT).map_err(|error| Error::Invalid(format!("Run pmset: {error}")))?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(Error::Invalid(format!("Run pmset: {reason}")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_modes_parse_on_macs_with_and_without_high_power() {
        assert_eq!(parse("Currently in use:\n standby 1\n lowpowermode         1\n"), Some(("lowpowermode", 1)));
        assert_eq!(parse(" lowpowermode 0\n powermode            2\n"), Some(("powermode", 2)));
        assert_eq!(parse(" standby 1\n"), None);
    }
}

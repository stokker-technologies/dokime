// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

// The update helper's entry point; see the library for what it does. It runs with no window and logs
// to `helper.log` beside the staged update.

// No Console Window Opens for It on Windows.
#![windows_subsystem = "windows"]

use std::fs::OpenOptions;
use std::process::ExitCode;

use dokime_desktop::updates::helper::Plan;

fn main() -> ExitCode {
    let plan = match Plan::parse(std::env::args_os().skip(1)) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("{}: {error}", dokime_desktop::updates::helper::NAME);
            return ExitCode::from(2);
        }
    };
    let mut log: Box<dyn std::io::Write> = match OpenOptions::new().create(true).append(true).open(plan.state.join("helper.log")) {
        Ok(file) => Box::new(file),
        Err(_) => Box::new(std::io::stderr()),
    };
    match plan.run(&mut log) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

//! A home for plug-ins and nothing else: what a [`Home::Rack`](astack_host::Home)
//! may start when the application itself should not be it, or is for another
//! system than the plug-ins.

use std::process::ExitCode;

fn main() -> ExitCode {
    astack_host::run_if_helper().unwrap_or_else(|| {
        eprintln!("a program that has plug-ins at home starts this one");
        ExitCode::FAILURE
    })
}

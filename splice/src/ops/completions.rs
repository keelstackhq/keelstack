//! `splice completions <shell>` (spec §3): needs no repo, config or environment.

use clap::CommandFactory;

use crate::cli::{Cli, CompletionsArgs, GlobalArgs};
use crate::output::Report;

pub fn run(global: &GlobalArgs, args: &CompletionsArgs) -> Report {
    let mut script = Vec::new();
    clap_complete::generate(args.shell, &mut Cli::command(), "splice", &mut script);
    let script = String::from_utf8_lossy(&script);
    let mut report = Report::new("completions");
    // `--json` keeps stdout to one object, so the script travels in `messages`.
    if global.json {
        report.msg(script);
    } else {
        report.lines = script.lines().map(str::to_string).collect();
    }
    report
}

//! `berth completions <shell>` (spec §3): the shell's completion script on stdout.

use clap::CommandFactory;

use crate::cli::{Cli, CompletionsArgs};
use crate::report::{Action, Item, Report};

pub fn completions(args: &CompletionsArgs) -> Report {
    let mut script = Vec::new();
    clap_complete::generate(args.shell, &mut Cli::command(), "berth", &mut script);
    let mut report = Report::new("completions");
    report.items.push(Item::new(
        "completions",
        args.shell.to_string(),
        Action::Ok,
        "run without --json to print the script",
    ));
    report.text = Some(String::from_utf8_lossy(&script).into_owned());
    report
}

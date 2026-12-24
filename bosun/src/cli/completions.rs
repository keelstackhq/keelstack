//! `bosun completions <bash|zsh|fish>`: the shell completion script. `main` prints it raw, not in
//! the envelope (spec §1.2), so `source <(bosun completions bash)` works.

use super::{Cli, CompletionsArgs};
use clap::CommandFactory;
use clap_complete::Shell;

pub fn script(args: &CompletionsArgs) -> Vec<u8> {
    let shell = match args.shell.as_str() {
        "zsh" => Shell::Zsh,
        "fish" => Shell::Fish,
        _ => Shell::Bash,
    };
    let mut out = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "bosun", &mut out);
    out
}

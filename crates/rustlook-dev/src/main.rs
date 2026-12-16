//! Developer tools for Rustlook. Nothing here ships to users.

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use rustlook_core::logging;
use rustlook_core::paths::AppPaths;

#[derive(Parser)]
#[command(name = "rustlook-dev", version, about = "Developer tools for Rustlook")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prints the folders Rustlook uses on this machine.
    Paths,
    /// Signs in if needed, then prints the name and address of the mailbox owner (M1).
    Whoami,
    /// Opens Outlook Web and logs the shape of its API calls, with credentials masked (M1.5).
    Discover,
}

fn main() -> anyhow::Result<()> {
    logging::init("info");
    match Cli::parse().command {
        Command::Paths => paths(),
        Command::Whoami => bail!("`whoami` arrives with milestone M1 (bridge)"),
        Command::Discover => bail!("`discover` arrives with milestone M1.5 (endpoint discovery)"),
    }
}

fn paths() -> anyhow::Result<()> {
    let paths = AppPaths::detect().context("the OS gives no home folder")?;
    println!("data:            {}", paths.data_dir().display());
    println!("config:          {}", paths.config_file().display());
    println!("cache:           {}", paths.database().display());
    println!("browser profile: {}", paths.browser_profile().display());
    println!("logs:            {}", paths.log_dir().display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }
}

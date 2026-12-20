mod voice_memos;

use std::{collections::HashSet, os::macos::fs::FileTimesExt, path::PathBuf, time::Duration};

use anyhow::{Context, Result, ensure};
use clap::{CommandFactory, Parser, Subcommand};

#[derive(Parser)]
#[command(version, author, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List all voice memos
    List {},

    /// Export all voice memos to a directory
    Export {
        /// The directory to export the voice memos to
        output: PathBuf,
    },

    /// Generate shell completions
    Completions {
        /// The shell to generate the completions for
        #[arg(value_enum)]
        shell: clap_complete_command::Shell,
    },
}

fn validate_unique_names(voice_memos: &[voice_memos::VoiceMemo]) -> Result<()> {
    let mut seen_names = HashSet::new();
    for voice_memo in voice_memos {
        ensure!(
            seen_names.insert(voice_memo.name.as_str()),
            "multiple voice memos have the same name {}",
            voice_memo.name,
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::List {} => {
            let voice_memos =
                voice_memos::get_voice_memos().context("Failed to get voice memos")?;
            println!("Found {} voice memos:", voice_memos.len());
            println!("{:#?}", voice_memos);
        }
        Commands::Export { output } => {
            let voice_memos =
                voice_memos::get_voice_memos().context("Failed to get voice memos")?;

            validate_unique_names(&voice_memos)?;

            std::fs::create_dir_all(&output).with_context(|| {
                format!("Failed to create output directory {}", output.display())
            })?;

            let progress = {
                let progress = indicatif::ProgressBar::new(voice_memos.len() as u64);
                progress.set_style(
                    indicatif::ProgressStyle::with_template(
                        "[{elapsed_precise}/{eta_precise}] {bar} {pos}/{len}",
                    )
                    .unwrap(),
                );
                progress.enable_steady_tick(Duration::from_millis(200));
                progress
            };

            for voice_memo in voice_memos {
                let extension = voice_memo.path.extension().with_context(|| {
                    format!(
                        "Failed to get file extension for {}",
                        voice_memo.path.display()
                    )
                })?;
                let destination = output.join(format!(
                    "{}.{}",
                    voice_memo.name,
                    extension.to_string_lossy(),
                ));

                std::fs::copy(&voice_memo.path, &destination).with_context(|| {
                    format!(
                        "Failed to copy {} to {}",
                        voice_memo.path.display(),
                        destination.display()
                    )
                })?;

                let started_at = voice_memo.recording_started_at_system_time()?;
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&destination)
                    .with_context(|| {
                        format!("Failed to open {} to set timestamps", destination.display())
                    })?;
                file.set_times(
                    std::fs::FileTimes::new()
                        .set_created(started_at)
                        .set_modified(started_at),
                )
                .with_context(|| {
                    format!("Failed to set timestamps on {}", destination.display())
                })?;

                progress.inc(1);
            }

            progress.finish_with_message("Exported all voice memos");
        }
        Commands::Completions { shell } => {
            shell.generate(&mut Cli::command(), &mut std::io::stdout());
        }
    }
    Ok(())
}

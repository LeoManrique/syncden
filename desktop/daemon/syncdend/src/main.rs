//! `syncdend`, the binary edge of the Syncden daemon: it parses the command
//! line, installs logging, builds the tokio runtime and hands off to
//! [`syncden_core::run`]. All domain logic lives in `syncden-core`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use syncden_core::RunArgs;

/// The launch contract: `syncdend --config-dir <dir> --socket <path>`.
/// External tests depend on these flags.
#[derive(Parser, Debug)]
#[command(name = "syncdend", version, about = "Syncden sync daemon")]
struct Args {
    /// Configuration + state directory. When absent, the default platform
    /// location is resolved in `syncden_core::config`.
    #[arg(long = "config-dir")]
    config_dir: Option<PathBuf>,

    /// Unix domain socket path for the IPC server. When absent, defaults to
    /// `<config-dir>/daemon.sock`.
    #[arg(long = "socket")]
    socket: Option<PathBuf>,
}

fn main() -> ExitCode {
    let args = Args::parse();

    // Held until `main` returns: dropping it flushes the log file's writer.
    let logging = syncden_core::logging::init(args.config_dir.as_deref(), None);

    // Missing flags resolve to their defaults in `syncden_core`, not here.
    let run_args = RunArgs {
        log_file: logging.file().map(PathBuf::from),
        ..RunArgs::daemon(args.config_dir, args.socket)
    };

    match build_runtime() {
        Ok(rt) => match rt.block_on(syncden_core::run(run_args)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("syncdend: {err:#}");
                ExitCode::from(1)
            }
        },
        Err(err) => {
            eprintln!("syncdend: {err:#}");
            ExitCode::from(1)
        }
    }
}

/// Builds the multi-threaded tokio runtime.
fn build_runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    Ok(rt)
}

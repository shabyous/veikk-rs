use anyhow::{bail, Result};
use clap::Parser;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use veikk_rs::config::{self, Config};
use veikk_rs::device;
use veikk_rs::registry::DeviceSpec;

#[derive(Debug, Parser)]
#[command(
    name = "veikkd",
    version,
    about = "Wayland-native userspace driver for VEIKK A15 Pro / HK860 tablets"
)]
struct Args {
    /// Configuration file (default: $XDG_CONFIG_HOME/veikk-rs/config.toml)
    #[arg(short, long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Print raw and decoded reports instead of creating uinput devices
    #[arg(long)]
    dump_reports: bool,

    /// Enable verbose logging
    #[arg(short, long)]
    verbose: bool,
}

struct ActiveWorker {
    spec: &'static DeviceSpec,
    config: Arc<RwLock<Config>>,
    handle: thread::JoinHandle<()>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    init_logging(args.verbose);
    run(args)
}

fn init_logging(verbose: bool) {
    let default = if verbose { "debug" } else { "info" };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

fn run(args: Args) -> Result<()> {
    let config_path = args.config.unwrap_or_else(config::config_path);

    if args.dump_reports {
        let Some(detected) = device::scan().into_iter().next() else {
            bail!("no supported VEIKK tablet found (expected VID 0x2feb)");
        };
        println!(
            "# {} (PID 0x{:04x}) on {}",
            detected.spec.name,
            detected.pid,
            detected.path.display()
        );
        let file = device::open_and_init(&detected.path)?;
        return device::monitor(file);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let reload = Arc::new(AtomicBool::new(false));

    signal_hook::flag::register(signal_hook::consts::SIGINT, stop.clone())?;
    signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone())?;
    signal_hook::flag::register(signal_hook::consts::SIGHUP, reload.clone())?;

    let mut active: HashMap<PathBuf, ActiveWorker> = HashMap::new();
    let mut retry_after: HashMap<PathBuf, Instant> = HashMap::new();

    info!(config = %config_path.display(), "veikk-rs daemon started");

    while !stop.load(Ordering::Relaxed) {
        if reload.swap(false, Ordering::Relaxed) {
            info!("SIGHUP received; reloading configuration");
            for (device_path, worker) in active.iter() {
                match Config::load_for(worker.spec, &config_path) {
                    Ok(new_config) => {
                        let new_rotation = new_config.pen.rotation;
                        let mut guard = worker.config.write().expect("config lock poisoned");
                        let old_rotation = guard.pen.rotation;
                        *guard = new_config;
                        drop(guard);
                        if old_rotation != new_rotation {
                            warn!(
                                path = %device_path.display(),
                                "pen rotation changed; restart veikkd to rebuild uinput axes"
                            );
                        }
                        info!(path = %device_path.display(), "configuration reloaded");
                    }
                    Err(err) => {
                        error!(
                            path = %device_path.display(),
                            %err,
                            "configuration reload failed; keeping previous configuration"
                        );
                    }
                }
            }
        }

        for detected in device::scan() {
            if active.contains_key(&detected.path) {
                continue;
            }
            if let Some(last) = retry_after.get(&detected.path) {
                if last.elapsed() < Duration::from_secs(3) {
                    continue;
                }
            }

            let config = match Config::load_for(detected.spec, &config_path) {
                Ok(config) => config,
                Err(err) => {
                    error!(%err, "configuration error");
                    return Err(err);
                }
            };

            if let Some(pid) = config.device.pid {
                if pid != detected.pid {
                    continue;
                }
            }

            let spec = detected.spec;
            let shared = Arc::new(RwLock::new(config));
            let worker_config = shared.clone();
            let worker_stop = stop.clone();
            let device_path = detected.path.clone();
            let handle = thread::spawn(move || {
                device::run_worker(detected, worker_config, worker_stop);
            });
            active.insert(
                device_path.clone(),
                ActiveWorker {
                    spec,
                    config: shared,
                    handle,
                },
            );
            retry_after.remove(&device_path);
        }

        let finished: Vec<PathBuf> = active
            .iter()
            .filter(|(_, worker)| worker.handle.is_finished())
            .map(|(path, _)| path.clone())
            .collect();
        for path in finished {
            active.remove(&path);
            retry_after.insert(path, Instant::now());
        }

        thread::sleep(Duration::from_millis(500));
    }

    info!("veikk-rs daemon stopping");
    Ok(())
}

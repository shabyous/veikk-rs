use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use veikk_rs::config::{self, Config};
use veikk_rs::device;
use veikk_rs::registry::{self, DeviceSpec};

#[derive(Debug, Parser)]
#[command(
    name = "veikkctl",
    version,
    about = "Configure and inspect the veikk-rs tablet driver"
)]
struct Args {
    /// Configuration file (default: $XDG_CONFIG_HOME/veikk-rs/config.toml)
    #[arg(short, long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// List connected supported tablets
    List,
    /// Print raw and decoded reports (Ctrl-C to stop)
    Monitor,
    /// Print the configuration file path
    Path,
    /// Write a fully expanded default configuration
    Init {
        /// Overwrite an existing file
        #[arg(long)]
        force: bool,
    },
    /// Print the configuration (or built-in defaults if no file exists)
    Show,
    /// Validate the configuration
    Check,
    /// Open the configuration in $VISUAL / $EDITOR
    Edit,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let path = args.config.unwrap_or_else(config::config_path);
    match args.command {
        Commands::List => list(),
        Commands::Monitor => monitor(),
        Commands::Path => {
            println!("{}", path.display());
            Ok(())
        }
        Commands::Init { force } => init(&path, force),
        Commands::Show => show(&path),
        Commands::Check => check(&path),
        Commands::Edit => edit(&path),
    }
}

fn first_supported_spec() -> &'static DeviceSpec {
    device::scan()
        .first()
        .map(|detected| detected.spec)
        .or_else(|| registry::find_by_pid(0x0006))
        .unwrap_or_else(|| &registry::all()[0])
}

fn list() -> Result<()> {
    let found = device::scan();
    if found.is_empty() {
        println!("No supported VEIKK tablet found (VID 0x2feb).");
        return Ok(());
    }
    println!("{:<12} {:<8} {:<20} PATH", "HIDRAW", "PID", "MODEL");
    for detected in found {
        println!(
            "{:<12} 0x{:04x}  {:<20} {}",
            detected
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            detected.pid,
            detected.spec.name,
            detected.path.display()
        );
    }
    Ok(())
}

fn monitor() -> Result<()> {
    let found = device::scan();
    let Some(detected) = found.first() else {
        bail!("no supported VEIKK tablet found (VID 0x2feb)");
    };
    println!(
        "# {} (PID 0x{:04x}) on {}",
        detected.spec.name,
        detected.pid,
        detected.path.display()
    );
    let file = device::open_and_init(&detected.path)?;
    device::monitor(file)
}

fn init(path: &PathBuf, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "{} already exists; use --force to overwrite",
            path.display()
        );
    }
    let spec = first_supported_spec();
    let config = Config::for_spec(spec);
    let text = render_config(&config)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    println!(
        "Wrote configuration for {} to {}",
        spec.name,
        path.display()
    );
    Ok(())
}

fn show(path: &PathBuf) -> Result<()> {
    if path.exists() {
        print!(
            "{}",
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?
        );
        return Ok(());
    }
    let spec = first_supported_spec();
    println!(
        "# {} does not exist; showing built-in defaults for {}",
        path.display(),
        spec.name
    );
    print!("{}", render_config(&Config::for_spec(spec))?);
    Ok(())
}

fn check(path: &PathBuf) -> Result<()> {
    if !path.exists() {
        println!(
            "{} does not exist; built-in defaults are valid.",
            path.display()
        );
        return Ok(());
    }
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let user: Config =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let spec = user
        .device
        .pid
        .and_then(registry::find_by_pid)
        .unwrap_or_else(first_supported_spec);
    let config = Config::load_for(spec, path)?;
    println!(
        "{} is valid for {} ({} keys, {} dial groups)",
        path.display(),
        spec.name,
        config.key.len(),
        config.dial.groups.len()
    );
    Ok(())
}

fn edit(path: &PathBuf) -> Result<()> {
    if !path.exists() {
        init(path, false)?;
    }
    let editor = env::var("VISUAL")
        .or_else(|_| env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".to_string());
    let status = Command::new(&editor)
        .arg(path)
        .status()
        .with_context(|| format!("launching editor {editor:?}"))?;
    if !status.success() {
        bail!("editor {editor:?} exited with {status}");
    }
    check(path)
}

fn render_config(config: &Config) -> Result<String> {
    let mut text = String::from(
        "# veikk-rs configuration\n\
         #\n\
         # Key names are evdev-style: F5, A, LEFTCTRL, SPACE, BRACKETLEFT, ...\n\
         # Action types: keys (tap a combo), hold (hold while pressed),\n\
         # mouse (button), wheel (relative steps), none (disabled).\n\
         #\n\
         # [[key]] entries are merged by index over the built-in defaults.\n\
         # [[dial.groups]] replaces the default dial groups.\n\n",
    );
    text.push_str(&config.to_toml()?);
    Ok(text)
}

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use veikk_rs::config::{self, Config};
use veikk_rs::device;
use veikk_rs::display;
use veikk_rs::protocol::{self, PenReport, Report};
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
    /// Measure pressure and tilt on the connected tablet and save the calibration
    Calibrate,
    /// List monitors and pin the tablet to one output (MangoWC)
    Display {
        #[command(subcommand)]
        action: DisplayAction,
    },
}

#[derive(Debug, Subcommand)]
enum DisplayAction {
    /// List monitors known to MangoWC
    List,
    /// Show the current veikk-rs output rule
    Status,
    /// Pin the tablet to a monitor (for example HDMI-A-1)
    Set { monitor: String },
    /// Make the tablet follow the focused monitor
    Focus,
    /// Remove the veikk-rs output rule
    Clear,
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
        Commands::Calibrate => calibrate(&path),
        Commands::Display { action } => display_command(action),
    }
}

fn display_command(action: DisplayAction) -> Result<()> {
    if !display::is_available() {
        display::print_generic_help();
        return Ok(());
    }

    match action {
        DisplayAction::List => {
            for monitor in display::monitors()? {
                println!("{}", monitor.description());
            }
        }
        DisplayAction::Status => match display::current_block()? {
            Some(lines) => {
                println!("Current veikk-rs output rule:");
                for line in lines {
                    println!("  {line}");
                }
            }
            None => println!("No veikk-rs output rule is configured."),
        },
        DisplayAction::Set { monitor } => display::set_output(Some(&monitor), false)?,
        DisplayAction::Focus => display::set_output(None, true)?,
        DisplayAction::Clear => display::clear_output()?,
    }
    Ok(())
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

fn calibrate(path: &PathBuf) -> Result<()> {
    let Some(detected) = device::scan().into_iter().next() else {
        bail!("no supported VEIKK tablet found (VID 0x2feb)");
    };

    println!(
        "Calibrating {} (PID 0x{:04x}) on {}.",
        detected.spec.name,
        detected.pid,
        detected.path.display()
    );
    println!("Stop veikkd before calibrating, otherwise it competes for reports.");
    println!("Follow the prompts; each step is measured for a few seconds.");
    println!("Starting in 5 seconds...\n");
    std::io::stdout().flush()?;
    std::thread::sleep(Duration::from_secs(5));

    let mut file = device::open_and_init(&detected.path)?;

    println!("[1/6] Press the pen tip as hard as you can for 5 seconds...");
    std::io::stdout().flush()?;
    let mut observed_pressure = 0u16;
    read_pen_for(&mut file, Duration::from_secs(5), |pen| {
        observed_pressure = observed_pressure.max(pen.pressure);
    })?;
    println!("      observed max raw pressure: {observed_pressure}");

    println!("\n[2/6] Hold the pen vertically for 3 seconds (do not touch the tip)...");
    std::io::stdout().flush()?;
    let (vertical_x, vertical_y) = measure_vertical(&mut file, Duration::from_secs(3))?;
    println!("      vertical tilt: x={vertical_x} y={vertical_y}");

    println!("\n[3/6] Tilt the pen fully LEFT for 3 seconds...");
    std::io::stdout().flush()?;
    let min_x = measure_tilt_x(&mut file, Duration::from_secs(3), true)?;
    println!("      tilt X minimum: {min_x}");

    println!("\n[4/6] Tilt the pen fully RIGHT for 3 seconds...");
    std::io::stdout().flush()?;
    let max_x = measure_tilt_x(&mut file, Duration::from_secs(3), false)?;
    println!("      tilt X maximum: {max_x}");

    println!("\n[5/6] Tilt the pen fully toward the TOP edge for 3 seconds...");
    std::io::stdout().flush()?;
    let min_y = measure_tilt_y(&mut file, Duration::from_secs(3), true)?;
    println!("      tilt Y minimum: {min_y}");

    println!("\n[6/6] Tilt the pen fully toward the BOTTOM edge for 3 seconds...");
    std::io::stdout().flush()?;
    let max_y = measure_tilt_y(&mut file, Duration::from_secs(3), false)?;
    println!("      tilt Y maximum: {max_y}");

    let tilt_range = calibrated_tilt_range(min_x, max_x, min_y, max_y, detected.spec.tilt_range);
    let max_pressure = calibrated_pressure(observed_pressure, detected.spec.max_pressure);

    let mut config = Config::load_for(detected.spec, path)?;
    config.device.pid = Some(detected.pid);
    config.device.min_pressure = Some(0);
    config.device.max_pressure = Some(max_pressure);
    config.device.tilt_range = Some(tilt_range);
    config.pen.tilt.enabled = true;
    config.pen.tilt.offset_x = vertical_x;
    config.pen.tilt.offset_y = vertical_y;
    config.pen.tilt.scale_x = 1.0;
    config.pen.tilt.scale_y = 1.0;
    config.validate(detected.spec)?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(path, render_config(&config)?)
        .with_context(|| format!("writing {}", path.display()))?;

    println!("\nCalibration saved to {}.", path.display());
    println!("  pressure: 0..{max_pressure} (observed {observed_pressure})");
    println!("  tilt: +/-{tilt_range}, offset x={vertical_x} y={vertical_y}");
    println!("Restart veikkd to apply the new calibration.");
    Ok(())
}

fn read_pen_for(
    file: &mut fs::File,
    duration: Duration,
    mut on_pen: impl FnMut(&PenReport),
) -> Result<()> {
    let fd = file.as_raw_fd();
    let deadline = Instant::now() + duration;
    let mut buf = [0u8; 64];

    while Instant::now() < deadline {
        let mut pollfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pollfd, 1, 100) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }
        if rc == 0 || pollfd.revents & libc::POLLIN == 0 {
            continue;
        }

        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                for chunk in buf[..n].chunks_exact(protocol::REPORT_LEN) {
                    if let Some(Report::Pen(pen)) = protocol::parse(chunk) {
                        if pen.in_range() {
                            on_pen(&pen);
                        }
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn measure_vertical(file: &mut fs::File, duration: Duration) -> Result<(i8, i8)> {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    read_pen_for(file, duration, |pen| {
        xs.push(pen.tilt_x);
        ys.push(pen.tilt_y);
    })?;
    Ok((mode(&xs), mode(&ys)))
}

fn measure_tilt_x(file: &mut fs::File, duration: Duration, minimum: bool) -> Result<i8> {
    let mut value: Option<i8> = None;
    read_pen_for(file, duration, |pen| {
        value = Some(match value {
            Some(current) if minimum => current.min(pen.tilt_x),
            Some(current) => current.max(pen.tilt_x),
            None => pen.tilt_x,
        });
    })?;
    Ok(value.unwrap_or(0))
}

fn measure_tilt_y(file: &mut fs::File, duration: Duration, minimum: bool) -> Result<i8> {
    let mut value: Option<i8> = None;
    read_pen_for(file, duration, |pen| {
        value = Some(match value {
            Some(current) if minimum => current.min(pen.tilt_y),
            Some(current) => current.max(pen.tilt_y),
            None => pen.tilt_y,
        });
    })?;
    Ok(value.unwrap_or(0))
}

fn calibrated_tilt_range(min_x: i8, max_x: i8, min_y: i8, max_y: i8, spec_range: u8) -> u8 {
    let observed = [min_x, max_x, min_y, max_y]
        .into_iter()
        .map(|value| i32::from(value).abs())
        .max()
        .unwrap_or(0);
    observed.max(i32::from(spec_range)).clamp(1, 127) as u8
}

fn calibrated_pressure(observed: u16, spec_max: u32) -> u32 {
    u32::from(observed).max(spec_max).max(1)
}

fn mode(values: &[i8]) -> i8 {
    let mut counts: BTreeMap<i8, usize> = BTreeMap::new();
    for value in values {
        *counts.entry(*value).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(value, _)| value)
        .unwrap_or(0)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_returns_the_most_common_value() {
        assert_eq!(mode(&[0, 0, 1, 0, -2, 1]), 0);
        assert_eq!(mode(&[3]), 3);
        assert_eq!(mode(&[]), 0);
    }

    #[test]
    fn tilt_range_never_shrinks_below_the_spec() {
        assert_eq!(calibrated_tilt_range(0, 0, 0, 0, 80), 80);
        assert_eq!(calibrated_tilt_range(-40, 40, -30, 30, 80), 80);
        assert_eq!(calibrated_tilt_range(-100, 90, 0, 0, 80), 100);
    }

    #[test]
    fn pressure_never_shrinks_below_the_spec() {
        assert_eq!(calibrated_pressure(0, 8191), 8191);
        assert_eq!(calibrated_pressure(8182, 8191), 8191);
        assert_eq!(calibrated_pressure(9000, 8191), 9000);
    }
}

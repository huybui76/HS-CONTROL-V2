//! Run the selftest and write a report.
//!
//! ```text
//! hs-selftest --html /tmp/selftest.html
//! hs-selftest --json --audio-out "BlackHole 16ch" --ltc-in "USB Audio" --midi-in "APC mini"
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use hs_selftest::{Report, ReportFormat, Suite};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Write the report here. Defaults to stdout; the format is chosen by the extension.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Print JSON instead of HTML.
    #[arg(long)]
    json: bool,
    /// The audio output the show uses.
    #[arg(long, default_value = "")]
    audio_out: String,
    /// The audio input carrying LTC.
    #[arg(long, default_value = "")]
    ltc_in: String,
    /// The MIDI input the controller is on.
    #[arg(long, default_value = "")]
    midi_in: String,
    /// OSC destinations, as `host:port`. May be repeated.
    #[arg(long = "osc")]
    osc: Vec<String>,
    /// Ports the machine must be able to bind.
    #[arg(long = "port")]
    ports: Vec<u16>,
    /// Directory autosave writes to.
    #[arg(long)]
    autosave_dir: Option<PathBuf>,
    /// Exit non-zero when anything failed, so a script can gate on it.
    #[arg(long)]
    strict: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();

    let mut suite = Suite::new();
    suite.audio_output = args.audio_out;
    suite.ltc_input = args.ltc_in;
    suite.midi_input = args.midi_in;
    suite.autosave_dir = args.autosave_dir;
    if !args.ports.is_empty() {
        suite.ports = args.ports;
    }
    for target in &args.osc {
        match target.rsplit_once(':') {
            Some((host, port)) => match port.parse::<u16>() {
                Ok(port) => suite.osc_targets.push((host.to_owned(), port)),
                Err(_) => {
                    eprintln!("{target}: the port is not a number");
                    return ExitCode::from(2);
                }
            },
            None => {
                eprintln!("{target}: expected host:port");
                return ExitCode::from(2);
            }
        }
    }

    let checks = suite.run();
    let machine = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "this machine".into());
    let report = Report::new(machine, checks);
    let format = if args.json {
        ReportFormat::Json
    } else {
        ReportFormat::Html
    };
    let text = report.render(format);

    match &args.out {
        Some(path) => {
            if let Err(error) = std::fs::write(path, &text) {
                eprintln!("cannot write {}: {error}", path.display());
                return ExitCode::from(2);
            }
            eprintln!(
                "{} check(s): {} pass, {} fail — {}",
                report.checks.len(),
                report.counts().0,
                report.counts().1,
                path.display()
            );
        }
        None => println!("{text}"),
    }

    if args.strict && !report.passed() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

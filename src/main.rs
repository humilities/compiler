//! Command line for the kite compiler.

use std::env;
use std::fs;
use std::io;
use std::process::ExitCode;

use kite::Error;

const USAGE: &str = "\
Usage: kite run <file.kite>

Compile and run a kite program.
";

fn main() -> ExitCode {
    match try_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn try_main() -> Result<(), Error> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None | Some("-h") | Some("--help") => {
            print!("{USAGE}");
            Ok(())
        }
        Some("run") => {
            let Some(path) = args.next() else {
                return Err(Error::plain(format!("missing file name\n\n{USAGE}")));
            };
            if args.next().is_some() {
                return Err(Error::plain(format!("too many arguments\n\n{USAGE}")));
            }
            let source = read_source(&path)?;
            for line in kite::run(&source)? {
                println!("{line}");
            }
            Ok(())
        }
        Some(command) => Err(Error::plain(format!(
            "unknown command '{command}'\n\n{USAGE}"
        ))),
    }
}

fn read_source(path: &str) -> Result<String, Error> {
    match fs::read_to_string(path) {
        Ok(source) => Ok(source),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(Error::plain(format!(
            "could not read '{path}': file not found"
        ))),
        Err(err) => Err(Error::plain(format!("could not read '{path}': {err}"))),
    }
}

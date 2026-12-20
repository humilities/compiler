//! Command line for the kite compiler.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kite::Error;

const USAGE: &str = "\
Usage:
  kite run <file.kite>
  kite asm <file.kite>
  kite build <file.kite> [-o <output>]

Compile and run a kite program, emit x86_64 assembly, or build a native executable.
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
            let path = single_file_arg(&mut args)?;
            let source = read_source(&path)?;
            for line in kite::run(&source)? {
                println!("{line}");
            }
            Ok(())
        }
        Some("asm") => {
            let path = single_file_arg(&mut args)?;
            let source = read_source(&path)?;
            let asm = kite::compile_to_x86_64_asm(&source)?;
            print!("{asm}");
            Ok(())
        }
        Some("build") => {
            let (path, output) = parse_build_args(&mut args)?;
            let source = read_source(&path)?;
            let output_path = output.unwrap_or_else(|| default_output_path(&path));
            kite::build_x86_64(&source, &output_path)
        }
        Some(command) => Err(Error::plain(format!(
            "unknown command '{command}'\n\n{USAGE}"
        ))),
    }
}

fn single_file_arg(args: &mut impl Iterator<Item = String>) -> Result<String, Error> {
    let Some(path) = args.next() else {
        return Err(Error::plain(format!("missing file name\n\n{USAGE}")));
    };
    if args.next().is_some() {
        return Err(Error::plain(format!("too many arguments\n\n{USAGE}")));
    }
    Ok(path)
}

fn parse_build_args(
    args: &mut impl Iterator<Item = String>,
) -> Result<(String, Option<PathBuf>), Error> {
    let Some(path) = args.next() else {
        return Err(Error::plain(format!("missing file name\n\n{USAGE}")));
    };
    let Some(flag) = args.next() else {
        return Ok((path, None));
    };
    if flag != "-o" {
        return Err(Error::plain(format!(
            "unexpected argument '{flag}'\n\n{USAGE}"
        )));
    }
    let Some(output) = args.next() else {
        return Err(Error::plain(format!(
            "missing output path after '-o'\n\n{USAGE}"
        )));
    };
    if args.next().is_some() {
        return Err(Error::plain(format!("too many arguments\n\n{USAGE}")));
    }
    Ok((path, Some(PathBuf::from(output))))
}

fn default_output_path(input: &str) -> PathBuf {
    match Path::new(input).file_stem() {
        Some(stem) if !stem.is_empty() => PathBuf::from(stem),
        _ => PathBuf::from("a.out"),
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

//! CLI 入口：處理參數與檔案，串接 checker、code generator、GCC。

mod ast;
mod checker;
mod codegen;
mod error;
mod parser;
#[cfg(test)]
mod tests;
mod token;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};

struct Options {
	source: PathBuf,
	output: Option<PathBuf>,
	run: bool,
	emit_c_only: bool,
	check_only: bool,
}

fn usage() -> &'static str {
	"Usage: easygold <source.eg> [-o <executable>] [--run] [--emit-c-only] [--check]\n\nCompiles EasyGold to a sibling .c file, then calls GCC. --check runs parsing, type, ownership, and borrow checks only."
}

fn parse_options() -> Result<Options, String> {
	let mut args = env::args().skip(1);
	let mut source = None;
	let mut output = None;
	let mut run = false;
	let mut emit_c_only = false;
	let mut check_only = false;

	while let Some(arg) = args.next() {
		match arg.as_str() {
			"-h" | "--help" => {
				println!("{}", usage());
				process::exit(0);
			}
			"--run" => run = true,
			"--emit-c-only" => emit_c_only = true,
			"--check" | "check" => check_only = true,
			"-o" | "--output" => output = Some(PathBuf::from(args.next().ok_or("expected path after -o")?)),
			_ if arg.starts_with('-') => return Err(format!("unknown option {arg:?}\n{}", usage())),
			_ if source.is_none() => source = Some(PathBuf::from(arg)),
			_ => return Err(format!("unexpected argument {arg:?}\n{}", usage())),
		}
	}

	Ok(Options {
		source: source.ok_or_else(|| usage().to_string())?,
		output,
		run,
		emit_c_only,
		check_only,
	})
}

fn run() -> Result<i32, String> {
	let options = parse_options()?;
	let source = fs::read_to_string(&options.source).map_err(|error| format!("{}: {error}", options.source.display()))?;

	if options.check_only {
		checker::check_source(&source).map_err(|error| format!("{}:{error}", options.source.display()))?;
		println!("Checked {} (syntax, types, ownership, and borrows are valid)", options.source.display());
		return Ok(0);
	}

	let c_source = codegen::compile(&source).map_err(|error| format!("{}:{error}", options.source.display()))?;
	let c_path = options.source.with_extension("c");
	fs::write(&c_path, c_source).map_err(|error| format!("{}: {error}", c_path.display()))?;
	if options.emit_c_only {
		println!("Generated {}", c_path.display());
		return Ok(0);
	}

	let executable = options.output.unwrap_or_else(|| options.source.with_extension(""));
	let status = Command::new("gcc")
		.args(["-std=c11", "-Wall", "-Wextra", "-fwrapv"])
		.arg(&c_path)
		.arg("-o")
		.arg(&executable)
		.status()
		.map_err(|error| format!("could not invoke gcc: {error}"))?;
	if !status.success() { return Ok(status.code().unwrap_or(1)); }

	println!("Built {} (generated {})", executable.display(), c_path.display());
	if options.run {
		let executable_path = if executable.is_absolute() {
			executable
		} else {
			env::current_dir().map_err(|error| error.to_string())?.join(executable)
		};
		let status = Command::new(executable_path).status().map_err(|error| format!("could not run executable: {error}"))?;
		return Ok(status.code().unwrap_or(1));
	}
	Ok(0)
}

fn main() {
	match run() {
		Ok(code) => process::exit(code),
		Err(error) => {
			eprintln!("error: {error}");
			process::exit(1);
		}
	}
}

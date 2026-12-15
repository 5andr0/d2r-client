//! CLI entrypoint for generating deterministic level-99 offline test saves.
//!
//! Usage:
//!   d2r-test-saves --out DIR [--format all|classic|d2r]

use std::env;
use std::path::PathBuf;
use std::process;

use d2r_test_saves::{generate_all, generate_classic_roster, generate_d2r_roster, write_saves};

fn usage() -> ! {
    eprintln!("usage: d2r-test-saves --out DIR [--format all|classic|d2r]");
    process::exit(2);
}

fn main() {
    let mut args = env::args().skip(1);
    let mut out: Option<PathBuf> = None;
    let mut format = String::from("all");

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => {
                out = Some(PathBuf::from(args.next().unwrap_or_else(|| usage())));
            }
            "--format" => {
                format = args.next().unwrap_or_else(|| usage());
            }
            "-h" | "--help" => usage(),
            _ => {
                eprintln!("d2r-test-saves: unknown argument: {arg}");
                usage();
            }
        }
    }

    let Some(out_dir) = out else {
        usage();
    };

    let saves = match format.as_str() {
        "all" => generate_all(),
        "classic" => generate_classic_roster(),
        "d2r" => generate_d2r_roster(),
        other => {
            eprintln!("d2r-test-saves: unsupported --format {other:?} (expected all, classic, or d2r)");
            process::exit(2);
        }
    };

    let saves = match saves {
        Ok(s) => s,
        Err(err) => {
            eprintln!("d2r-test-saves: generation failed: {err}");
            process::exit(1);
        }
    };

    if let Err(err) = write_saves(&out_dir, &saves) {
        eprintln!("d2r-test-saves: write failed: {err}");
        process::exit(1);
    }

    for save in &saves {
        println!(
            "{}/{} class={} version={} bytes={}",
            save.folder,
            save.filename,
            save.class_id,
            save.version,
            save.bytes.len()
        );
    }
}

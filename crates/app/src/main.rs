//! Composition root: parses the command line, wires the adapters into the review use
//! case, and opens the window. Holds no logic of its own.
mod cli;
mod ui;

use std::{path::Path, process};

use proofview_core::application::review::load_review;
use verify_core::{files::FsFiles, lean::LeanScanner, rust::RustScanner};

fn main() {
    let Some(args) = cli::parse(std::env::args().skip(1)) else {
        eprintln!("{}", cli::USAGE);
        process::exit(2);
    };
    let review = load_review(
        &FsFiles,
        &RustScanner,
        &LeanScanner,
        Path::new(&args.rust_path),
        Path::new(&args.lean_path),
        &args.module,
    )
    .unwrap_or_else(|e| {
        eprintln!("cannot load inputs: {e}");
        process::exit(1);
    });
    ui::run(review);
}

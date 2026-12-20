//! Composition root: parses the command line, wires the adapters into the use cases,
//! and opens the window. Holds no logic of its own.
mod cli;
mod ui;

use std::{process, sync::Arc};

use proofview_core::application::{review::load_review, workspace::discover};
use verify_core::{
    files::FsFiles,
    highlight::{SyntectHighlighter, extensions_dir, install},
    lean::LeanScanner,
    rust::RustScanner,
};

fn main() {
    let Some(mode) = cli::parse(std::env::args().skip(1)) else {
        eprintln!("{}", cli::USAGE);
        process::exit(2);
    };
    if let cli::Mode::Install(folder) = &mode {
        process::exit(install_extension(folder));
    }
    // Grammars load on the first review, on the background executor, not here.
    let colors = Arc::new(SyntectHighlighter::new(extensions_dir()));
    let services = ui::Services {
        discover: Arc::new(|root| discover(&FsFiles, root)),
        load: Arc::new(move |target| {
            load_review(&FsFiles, &RustScanner, &LeanScanner, &*colors, target)
        }),
    };
    ui::run(mode, services);
}

/// `proofview --install <folder>`: the exit code, with errors on stderr.
fn install_extension(folder: &std::path::Path) -> i32 {
    let Some(dir) = extensions_dir() else {
        eprintln!("proofview: cannot find the extensions directory; set PROOFVIEW_EXTENSIONS");
        return 1;
    };
    match install(folder, &dir) {
        Ok(installed) => {
            println!("Installed {}", installed.display());
            0
        }
        Err(e) => {
            eprintln!("proofview: cannot install {}: {e}", folder.display());
            1
        }
    }
}

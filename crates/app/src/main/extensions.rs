//! Loading and installing extensions.
use crate::ui;
use pr00fview_core::domain::{
    activation::{Activation, data_id},
    remote::extension_link,
};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};
use verify_core::{
    extension_releases, extension_repository, extension_watch, external,
    highlight::{extensions_dir, install},
    native_lsp::{self, NativeTool},
};

/// What the folders of the installed extensions hold now.
pub(super) fn extension_stamp() -> extension_watch::Stamp {
    let places = [extensions_dir(), external::directory().ok()];
    extension_watch::stamp(&places.into_iter().flatten().collect::<Vec<_>>())
}

/// The folders of the data extensions that are not on.
pub(super) fn switched_off(activation: &Activation) -> BTreeSet<String> {
    let packs = verify_core::appearance::installed(extensions_dir().as_deref());
    let folders = packs.into_iter().map(|p| p.folder);
    folders
        .filter(|folder| !activation.active(&data_id(folder)))
        .collect()
}

/// Everything the installed extensions bring, but their grammars. Runs nothing from them.
pub(super) fn load_extensions(
    processes: &external::ServerProcesses,
    activation: &Activation,
) -> ui::LoadedExtensions {
    // Taken first: what changes while the rest is read counts as a change.
    let stamp = extension_stamp();
    let (dir, off) = (extensions_dir(), switched_off(activation));
    let added = installed_providers();
    let (palettes, mut problems) = verify_core::palettes::all_without(dir.as_deref(), &off);
    let (mut icons, more) = verify_core::icons::load_without(dir.as_deref(), &off);
    problems.extend(more);
    for folder in [external::directory().ok(), dir] {
        let (logos, more) = verify_core::icons::logos(folder.as_deref());
        icons.logos.extend(logos);
        // A file of icons that cannot be read was told above.
        let told = |problem: &String| problems.contains(problem);
        let more: Vec<_> = more.into_iter().filter(|p| !told(p)).collect();
        problems.extend(more);
    }
    for problem in problems {
        eprintln!("pr00fview: extension ignored: {problem}");
    }
    ui::LoadedExtensions {
        stamp,
        off: off.clone(),
        external: ui::External {
            natives: native_extensions(),
            appearances: appearance_extensions(),
            actions: verify_core::actions::built_in(),
            add: Arc::new(add_extension),
            fetch_link: Arc::new(|link| {
                let found = extension_repository::fetch(link)?;
                Ok((
                    found.offer()?,
                    Arc::new(move || found.install(&add_extension)),
                ))
            }),
            check_releases: Arc::new(extension_releases::check),
            install_release: Arc::new(extension_releases::install),
            uninstall: Arc::new({
                move |folder| {
                    let dir = extensions_dir().ok_or(std::io::ErrorKind::NotFound)?;
                    verify_core::appearance::uninstall(&dir, folder)?;
                    Ok(verify_core::palettes::all_without(Some(&dir), &off).0)
                }
            }),
            ..external_services(added.clone(), processes.clone())
        },
        execution: Some(Arc::new(external::Runs::new(
            added,
            Arc::new(verify_core::execution::LocalExecution),
        ))),
        palettes,
        icons,
        grammars: None,
    }
}

/// The installed extensions of data, which can only be removed.
pub(super) fn appearance_extensions() -> Vec<ui::AppearanceInfo> {
    verify_core::appearance::installed(extensions_dir().as_deref())
        .into_iter()
        .map(|p| ui::AppearanceInfo {
            folder: p.folder,
            palettes: p.palettes,
            icons: p.icons,
            coloring: p.coloring,
            actions: p.actions,
        })
        .collect()
}

/// What ships with Pr00fview, from the manifests compiled into it.
pub(super) fn native_extensions() -> Vec<ui::NativeInfo> {
    external::natives()
        .into_iter()
        .map(|n| ui::NativeInfo {
            id: n.id,
            name: n.name,
            category: n.category,
            suffixes: n.suffixes,
        })
        .collect()
}

/// The providers installed by the user. Listing them runs nothing from them.
pub(super) fn installed_providers() -> Arc<Vec<external::Installed>> {
    let (installed, problems) = match external::directory() {
        Ok(directory) => external::installed(&directory),
        Err(_) => Default::default(),
    };
    for problem in problems {
        eprintln!("pr00fview: ignored extension: {problem}");
    }
    Arc::new(installed)
}

/// What the interface needs to list, allow and start them.
pub(super) fn external_services(
    installed: Arc<Vec<external::Installed>>,
    processes: external::ServerProcesses,
) -> ui::External {
    let names = installed
        .iter()
        .filter(|i| i.category.is_some())
        .map(|i| (i.id.clone(), i.name.clone()))
        .collect();
    let runners = installed.iter().filter(|i| i.runs);
    let runners = runners.map(|i| i.id.clone()).collect();
    let mut linters: Vec<ui::LinterInfo> = installed
        .iter()
        .filter(|i| i.is_linter())
        .map(|i| ui::LinterInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let mut servers: Vec<ui::ServerInfo> = installed
        .iter()
        .filter(|i| i.language.is_some())
        .map(|i| ui::ServerInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let viewers = installed
        .iter()
        .filter(|i| i.viewer)
        .map(|i| ui::ViewerInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            suffixes: i.suffixes().to_vec(),
        })
        .collect();
    let shipped = external::natives().into_iter();
    let shipped = shipped.filter_map(|n| Some((n.id, n.name, n.panel?, Vec::new(), (false, true))));
    let added = installed.iter();
    let added = added.filter_map(|i| {
        let (panel, creates) = (i.panel.clone()?, i.creates.clone());
        Some((
            i.id.clone(),
            i.name.clone(),
            panel,
            creates,
            (i.header, false),
        ))
    });
    let panels = shipped
        .chain(added)
        .map(
            |(id, name, icon, creates, (header, built_in))| ui::PanelInfo {
                id,
                name,
                icon,
                creates,
                header,
                built_in,
            },
        )
        .collect();
    // An installed program keeps its id: the built-in tool of that id steps aside.
    let free = |tools: &'static [NativeTool]| -> Vec<&'static NativeTool> {
        let free = |n: &&NativeTool| installed.iter().all(|i| i.id != n.id);
        tools.iter().filter(free).collect()
    };
    let (launched, checking) = (free(&native_lsp::SERVERS), free(&native_lsp::LINTERS));
    let suffixes = |n: &NativeTool| n.suffixes.iter().map(|&s| s.to_owned()).collect();
    servers.extend(launched.iter().map(|n| ui::ServerInfo {
        id: n.id.into(),
        name: n.name.into(),
        suffixes: suffixes(n),
    }));
    linters.extend(checking.iter().map(|n| ui::LinterInfo {
        id: n.id.into(),
        name: n.name.into(),
        suffixes: suffixes(n),
    }));
    let natives = Arc::new([launched.clone(), checking.clone()].concat());
    let (linting, serving) = (installed.clone(), installed.clone());
    let killing = processes.clone();
    let (opening, started) = (installed.clone(), processes.clone());
    let (bound, checked, granted) = (installed.clone(), installed.clone(), installed);
    let bundled = natives.iter().map(|n| n.id.to_owned()).collect();
    let (looked, known, allowing) = (natives.clone(), natives.clone(), natives.clone());
    ui::External {
        natives: Vec::new(),
        actions: Vec::new(),
        names,
        runners,
        linters,
        servers,
        bundled,
        missing: Arc::new(move |root| {
            let path = native_lsp::search_path();
            looked
                .iter()
                .filter(|n| n.find(root, path.as_deref()).is_none())
                .map(|n| (n.id.to_owned(), n.install_command()))
                .collect()
        }),
        install: Arc::new(move |root, id| {
            known
                .iter()
                .find(|n| n.id == id)
                .ok_or(std::io::ErrorKind::NotFound)?
                .install(root)
        }),
        serve: Arc::new(move |root| {
            let grants = external::grants(root);
            let grant = |id: &str| grants.get(id).map(String::as_str);
            serving
                .iter()
                .filter_map(|i| external::bind_server(i, root, grant(&i.id), &processes))
                .chain(
                    launched
                        .iter()
                        .map(|n| n.bind(root, grant(n.id), &processes)),
                )
                .collect()
        }),
        panels,
        viewers,
        panel: Arc::new(move |root, id, file| {
            if id == verify_core::sql::ID {
                return verify_core::sql::program(root);
            }
            let (root, found) = (root?, opening.iter().find(|i| i.id == id)?);
            let grants = external::grants(root);
            let grant = grants.get(id).map(String::as_str);
            match file {
                Some(path) => external::bind_viewer(found, root, path, grant, &started),
                None => external::bind_panel(found, root, grant, &started),
            }
        }),
        kill_servers: Arc::new(move || killing.kill_all()),
        lint: Arc::new(move |root| {
            let grants = external::grants(root);
            let grant = |id: &str| grants.get(id).map(String::as_str);
            linting
                .iter()
                .filter_map(|i| external::bind_linter(i, root, grant(&i.id)))
                .chain(checking.iter().map(|n| n.bind_linter(root, grant(n.id))))
                .collect()
        }),
        bind: Arc::new(move |root, cancel| {
            let grants = external::grants(root);
            bound
                .iter()
                .filter_map(|i| {
                    let grant = grants.get(&i.id).map(String::as_str);
                    external::bind(i, root, grant, cancel.clone())
                })
                .collect()
        }),
        allowed: Arc::new(move |root| {
            let grants = external::grants(root);
            let path = native_lsp::search_path();
            let native = natives.iter().filter(|n| {
                grants.get(n.id).is_some_and(|grant| {
                    n.find(root, path.as_deref())
                        .and_then(|program| n.digest(&program).ok())
                        .as_ref()
                        == Some(grant)
                })
            });
            checked
                .iter()
                .filter(|i| {
                    let grant = grants.get(&i.id).map(String::as_str);
                    external::permits(i, grant).unwrap_or(false)
                })
                .map(|i| i.id.clone())
                .chain(native.map(|n| n.id.to_owned()))
                .collect()
        }),
        allow: Arc::new(move |root, id, allow| {
            let native = allowing.iter().find(|n| n.id == id && allow);
            let grant = match native {
                Some(n) => {
                    let path = native_lsp::search_path();
                    let program = n
                        .find(root, path.as_deref())
                        .ok_or(std::io::ErrorKind::NotFound)?;
                    Some(n.digest(&program)?)
                }
                None => granted
                    .iter()
                    .find(|i| i.id == id && allow)
                    .map(|_| external::ALLOWED.to_owned()),
            };
            external::set_grant(root, id, grant.as_deref())
        }),
        trust: Arc::new(verify_core::trust::answer),
        remember_trust: Arc::new(verify_core::trust::remember),
        ..ui::External::default()
    }
}

/// Copies the extension in `folder` where its kind lives. Runs nothing from it.
pub(super) fn add_extension(folder: &std::path::Path) -> std::io::Result<PathBuf> {
    let installed = if folder.join(external::MANIFEST).exists() {
        external::install(folder, &external::directory()?)?
    } else {
        let dir = extensions_dir().ok_or_else(|| {
            std::io::Error::other("cannot find the extensions directory; set PR00FVIEW_EXTENSIONS")
        })?;
        install(folder, &dir)?
    };
    // One that was there before may have come from a repository.
    if let Err(e) = extension_releases::forget(&installed) {
        eprintln!("pr00fview: the releases of the extensions cannot be read: {e}");
    }
    Ok(installed)
}

/// `pr00fview --install <folder or link>`: the exit code, with errors on stderr. A folder that
/// exists is never read as a link.
pub(super) fn install_extension(folder: &std::path::Path) -> i32 {
    let link = folder.to_str().filter(|_| !folder.exists());
    let done = match link.and_then(extension_link) {
        Some(link) => extension_repository::install(&link, &add_extension),
        None if link.is_some_and(|text| text.contains("://")) => Err(std::io::Error::other(
            "not a link to a GitHub repository or to one of its folders",
        )),
        None => add_extension(folder).map(|installed| vec![installed]),
    };
    match done {
        Ok(installed) => {
            for one in installed {
                println!("Installed {}", one.display());
            }
            0
        }
        Err(e) => {
            eprintln!("pr00fview: cannot install {}: {e}", folder.display());
            1
        }
    }
}

/// The built-in themes, for the interface tests: only this module reaches the adapters.
#[cfg(test)]
pub(crate) fn built_in_palettes() -> (Vec<pr00fview_core::domain::palette::Palette>, Vec<String>) {
    verify_core::palettes::all(None)
}

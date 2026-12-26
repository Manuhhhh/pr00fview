//! How a file opened from outside reaches a window that is already running.
//!
//! Every window listens on a socket of its own and writes down its project and when it last
//! had the focus, both in the folder of this user that the terminal service uses, which
//! nobody else can enter. A message is one path of an existing file: there is nothing else
//! the channel can ask for. Unix only; Windows would need a named pipe limited to the user.

#[cfg(unix)]
pub use unix::{Window, deliver};

#[cfg(unix)]
mod unix {
    use crate::terminal::{Env, endpoint};
    use std::{
        cmp::Reverse,
        ffi::OsString,
        fs,
        io::{self, Read, Write},
        net::Shutdown,
        os::unix::{
            ffi::{OsStrExt, OsStringExt},
            net::{UnixListener, UnixStream},
        },
        path::{Path, PathBuf},
        sync::atomic::{AtomicU32, AtomicU64, Ordering},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    /// Longer than any path Linux opens.
    const LONGEST: u64 = 4096;
    /// How long either end waits for the other.
    const PATIENCE: Duration = Duration::from_secs(2);
    const TAKEN: &[u8] = b"ok";

    /// This window, reachable for as long as it is kept.
    pub struct Window {
        socket: PathBuf,
        record: PathBuf,
        /// When it last had the focus, in milliseconds since 1970.
        focused: AtomicU64,
    }

    impl Window {
        /// Starts listening; every file sent here arrives on the receiver.
        pub fn listen(env: &Env) -> io::Result<(Self, smol::channel::Receiver<PathBuf>)> {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let folder = endpoint::prepare_folder(env)?;
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("window-{}-{number}", std::process::id());
            let socket = folder.join(format!("{name}.sock"));
            // Left by a window that had this process id and did not exit cleanly.
            let _ = fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket)?;
            let (opened, received) = smol::channel::bounded(64);
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    // A sender that fails is its own loss: the window keeps listening.
                    let _ = take(stream, &opened);
                    if opened.is_closed() {
                        return;
                    }
                }
            });
            let window = Self {
                record: folder.join(format!("{name}.json")),
                socket,
                focused: AtomicU64::new(0),
            };
            Ok((window, received))
        }

        /// Writes down the project this window shows; `focused` also that it has the focus now.
        pub fn publish(&self, root: Option<&Path>, focused: bool) -> io::Result<()> {
            if focused {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                self.focused
                    .store(now.as_millis() as u64, Ordering::Relaxed);
            }
            let record = serde_json::json!({
                // A path that is not UTF-8 cannot be written down: the window holds nothing.
                "root": root.and_then(Path::to_str),
                "focused": self.focused.load(Ordering::Relaxed),
            });
            // Renamed into place, so a sender never reads half a record.
            let draft = self.record.with_extension("new");
            fs::write(&draft, record.to_string())?;
            fs::rename(draft, &self.record)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.record);
            let _ = fs::remove_file(&self.socket);
        }
    }

    /// Reads one message and queues the file it names, if it names exactly one.
    fn take(mut stream: UnixStream, opened: &smol::channel::Sender<PathBuf>) -> io::Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        let mut bytes = Vec::new();
        (&stream).take(LONGEST + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LONGEST || bytes.contains(&0) {
            return Ok(());
        }
        let path = PathBuf::from(OsString::from_vec(bytes));
        if path.is_absolute() && path.is_file() && opened.try_send(path).is_ok() {
            stream.write_all(TAKEN)?;
        }
        Ok(())
    }

    struct Found {
        socket: PathBuf,
        record: PathBuf,
        root: Option<PathBuf>,
        focused: u64,
    }

    fn windows(folder: &Path) -> Vec<Found> {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries
            .filter_map(|entry| {
                let record = entry.path();
                let name = record.file_name()?.to_str()?;
                if !name.starts_with("window-") || !name.ends_with(".json") {
                    return None;
                }
                let stored: serde_json::Value =
                    serde_json::from_slice(&fs::read(&record).ok()?).ok()?;
                Some(Found {
                    socket: record.with_extension("sock"),
                    root: stored["root"].as_str().map(PathBuf::from),
                    focused: stored["focused"].as_u64()?,
                    record,
                })
            })
            .collect()
    }

    /// `file` as the window showing `root` names it, when that project holds it.
    fn within(root: Option<&Path>, file: &Path) -> Option<PathBuf> {
        let root = root?;
        let real = root.canonicalize().ok()?;
        Some(root.join(file.strip_prefix(real).ok()?))
    }

    fn send(socket: &Path, file: &Path) -> io::Result<bool> {
        let mut stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        stream.write_all(file.as_os_str().as_bytes())?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = Vec::new();
        stream.take(TAKEN.len() as u64).read_to_end(&mut answer)?;
        Ok(answer == TAKEN)
    }

    /// The window whose project holds the file takes it, else the one focused last.
    fn hand_over(folder: &Path, file: &Path) -> bool {
        let Ok(file) = file.canonicalize() else {
            return false;
        };
        let mut found = windows(folder);
        found.sort_by_cached_key(|w| {
            (
                within(w.root.as_deref(), &file).is_none(),
                Reverse(w.focused),
            )
        });
        for window in found {
            let named = within(window.root.as_deref(), &file);
            match send(&window.socket, named.as_deref().unwrap_or(&file)) {
                Ok(true) => return true,
                // Nobody listens there any more.
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    let _ = fs::remove_file(window.record);
                    let _ = fs::remove_file(window.socket);
                }
                _ => {}
            }
        }
        false
    }

    /// Hands each file to a running window and returns those that none took.
    pub fn deliver(env: &Env, files: &[PathBuf]) -> Vec<PathBuf> {
        let Ok(folder) = endpoint::prepare_folder(env) else {
            return files.to_vec();
        };
        let left = files.iter().filter(|file| !hand_over(&folder, file));
        left.cloned().collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            fs,
            io::{Read, Write},
            net::Shutdown,
            os::unix::{
                ffi::OsStringExt,
                fs::{PermissionsExt, symlink},
                net::UnixStream,
            },
            time::Duration,
        };

        struct Setup {
            dir: tempfile::TempDir,
            env: Env,
        }

        impl Setup {
            fn new() -> Self {
                let dir = tempfile::tempdir().unwrap();
                let env = Env::from([("XDG_RUNTIME_DIR".into(), dir.path().into())]);
                Self { dir, env }
            }

            fn file(&self, name: &str) -> PathBuf {
                let path = self.dir.path().canonicalize().unwrap().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, "x").unwrap();
                path
            }

            fn folder(&self) -> PathBuf {
                self.dir.path().join("pr00fview")
            }
        }

        fn later() {
            std::thread::sleep(Duration::from_millis(5));
        }

        #[test]
        fn a_file_goes_to_the_window_holding_it_and_else_to_the_last_focused() {
            let setup = Setup::new();
            let held = setup.file("a/src/x.rs");
            let loose = setup.file("elsewhere/notes.txt");
            let root = held.parent().unwrap().parent().unwrap();
            // A project reached through a link is named the way the window knows it.
            let link = setup.dir.path().join("link");
            symlink(root, &link).unwrap();
            let (a, to_a) = Window::listen(&setup.env).unwrap();
            let (b, to_b) = Window::listen(&setup.env).unwrap();
            a.publish(Some(&link), true).unwrap();
            later();
            b.publish(None, true).unwrap();

            assert!(deliver(&setup.env, &[held.clone(), loose.clone()]).is_empty());
            assert_eq!(to_a.try_recv(), Ok(link.join("src/x.rs")));
            assert!(to_a.try_recv().is_err());
            assert_eq!(to_b.try_recv(), Ok(loose.clone()));

            later();
            a.publish(Some(&link), true).unwrap();
            // A new project does not count as focus.
            b.publish(None, false).unwrap();
            assert!(deliver(&setup.env, std::slice::from_ref(&loose)).is_empty());
            assert_eq!(to_a.try_recv(), Ok(loose));
        }

        #[test]
        fn without_a_window_the_files_come_back_and_what_one_left_is_removed() {
            let setup = Setup::new();
            let file = setup.file("x.rs");
            let files = std::slice::from_ref(&file);
            assert_eq!(deliver(&setup.env, files), files);

            let (window, _to) = Window::listen(&setup.env).unwrap();
            window.publish(None, true).unwrap();
            drop(window);
            assert_eq!(fs::read_dir(setup.folder()).unwrap().count(), 0);

            // A window that was killed leaves both behind.
            fs::write(setup.folder().join("window-1-0.json"), r#"{"focused":1}"#).unwrap();
            assert_eq!(deliver(&setup.env, files), files);
            assert_eq!(fs::read_dir(setup.folder()).unwrap().count(), 0);
        }

        #[test]
        fn the_channel_takes_one_path_of_an_existing_file_and_nothing_else() {
            let setup = Setup::new();
            let file = setup.file("x.rs");
            let (window, to) = Window::listen(&setup.env).unwrap();
            window.publish(None, true).unwrap();
            let socket = fs::read_dir(setup.folder())
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "sock"))
                .unwrap();
            let send = |bytes: Vec<u8>| {
                let mut stream = UnixStream::connect(&socket).unwrap();
                // The window may hang up before reading all of a long message.
                let _ = stream.write_all(&bytes);
                let _ = stream.shutdown(Shutdown::Write);
                let mut answer = String::new();
                let _ = stream.read_to_string(&mut answer);
                answer
            };
            let bytes = |path: &Path| path.as_os_str().to_owned().into_vec();
            let two = [bytes(&file), vec![0], bytes(&file)].concat();
            for wrong in [
                Vec::new(),
                b"--agents close".to_vec(),
                b"x.rs".to_vec(),
                bytes(&file.with_file_name("missing")),
                bytes(file.parent().unwrap()),
                two,
                vec![b'/'; 100_000],
            ] {
                assert_eq!(send(wrong), "");
            }
            assert!(to.try_recv().is_err());
            assert_eq!(send(bytes(&file)), "ok");
            assert_eq!(to.try_recv(), Ok(file));
        }

        #[test]
        fn a_folder_someone_else_could_enter_is_not_used() {
            let setup = Setup::new();
            fs::create_dir(setup.folder()).unwrap();
            fs::set_permissions(setup.folder(), fs::Permissions::from_mode(0o755)).unwrap();
            assert!(Window::listen(&setup.env).is_err());
            let file = setup.file("x.rs");
            let files = std::slice::from_ref(&file);
            assert_eq!(deliver(&setup.env, files), files);
        }
    }
}

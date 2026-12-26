//! Where images pasted into a chat are kept, so its agent can read them by their path.
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// The folder of pasted images, under the user's cache, as `var` tells where that is.
pub fn folder(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |key: &str| var(key).map(PathBuf::from).filter(|p| p.is_absolute());
    let cache = absolute("XDG_CACHE_HOME").or_else(|| match cfg!(windows) {
        true => absolute("LOCALAPPDATA"),
        false => absolute("HOME").map(|home| home.join(".cache")),
    })?;
    Some(cache.join("pr00fview").join("attachments"))
}

/// Writes a new file in `folder` that only the user can read.
pub fn save_in(folder: PathBuf, bytes: &[u8], extension: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(&folder)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    for number in 0.. {
        let path = folder.join(format!("pasted-{}-{number}.{extension}", now.as_nanos()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(mut file) => return file.write_all(bytes).map(|()| path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("some number is free")
}

/// [`save_in`] the folder of this process's user.
pub fn save(bytes: &[u8], extension: &str) -> io::Result<PathBuf> {
    let folder = folder(|key| std::env::var_os(key))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no user cache folder"))?;
    save_in(folder, bytes, extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pasted_image_is_a_new_private_file_under_the_cache() {
        let cache = tempfile::tempdir().unwrap();
        let root = cache.path().to_owned();
        let found = folder(|key| (key == "XDG_CACHE_HOME").then(|| root.clone().into()));
        let found = found.unwrap();
        assert_eq!(found, root.join("pr00fview/attachments"));
        let first = save_in(found.clone(), b"one", "png").unwrap();
        let second = save_in(found, b"two", "png").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&first).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}

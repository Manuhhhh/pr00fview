//! Sounds played by the desktop's own command line players.
use pr00fview_core::ports::sound::Sounds;
use std::{
    io,
    path::Path,
    process::{Command, Stdio},
};

/// The first one installed plays.
const PLAYERS: [&str; 2] = ["pw-play", "paplay"];

pub struct LocalSounds;

impl Sounds for LocalSounds {
    fn play(&self, path: &Path) -> io::Result<()> {
        play_with(&PLAYERS, path)
    }
}

fn play_with(players: &[&str], path: &Path) -> io::Result<()> {
    if !path.is_absolute() || !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no such audio file",
        ));
    }
    for player in players {
        let run = Command::new(player)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match run {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => return Err(io::Error::other(format!("{player}: {status}"))),
        }
    }
    Err(io::Error::other("no audio player (pw-play or paplay)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_or_player_is_an_error_and_the_next_player_is_tried() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(play_with(&["true"], Path::new("/no/such.oga")).is_err());
        assert!(play_with(&["true"], Path::new("Cargo.toml")).is_err());
        assert!(play_with(&["pr00fview-no-player", "true"], &here).is_ok());
        assert!(play_with(&["false", "true"], &here).is_err());
        assert!(play_with(&["pr00fview-no-player"], &here).is_err());
    }
}

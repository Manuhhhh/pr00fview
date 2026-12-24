//! Sounds played by the desktop's own command line players, and read and cut with ffmpeg.
use crate::{platform, preferences::config_dir};
use pr00fview_core::{
    domain::clip::MAX_MILLIS,
    ports::sound::{Library, Sounds, Waveform},
};
use std::{
    f32::consts::TAU,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The first one installed plays.
#[cfg(unix)]
const PLAYERS: [&str; 2] = ["pw-play", "paplay"];

pub struct LocalSounds;

impl Sounds for LocalSounds {
    fn play(&self, path: &Path) -> io::Result<()> {
        existing(path)?;
        #[cfg(unix)]
        return play_with(&PLAYERS, path);
        #[cfg(windows)]
        platform::play(path)
    }

    fn library(&self) -> io::Result<Library> {
        library_in(&sounds_dir()?)
    }

    fn waveform(&self, path: &Path) -> io::Result<Waveform> {
        waveform(path)
    }

    fn cut(&self, source: &Path, start: u64, end: u64, name: Option<&str>) -> io::Result<PathBuf> {
        cut_in(&sounds_dir()?, source, start, end, name)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        remove_in(&sounds_dir()?, path)
    }
}

const RATE: u32 = 22_050;
/// The rate a file is read at to draw it, and the most of it that is read, in seconds.
const DRAWN_RATE: u64 = 8_000;
const LONGEST: &str = "1800";

/// The sounds that come with the application: name and notes as start, seconds and hertz
/// from and to.
type Note = (f32, f32, f32, f32);
const BUILT_IN: [(&str, &[Note]); 4] = [
    ("bell", &[(0., 0.9, 880., 880.)]),
    ("drop", &[(0., 0.25, 950., 320.)]),
    (
        "rise",
        &[
            (0., 0.18, 523., 523.),
            (0.12, 0.18, 659., 659.),
            (0.24, 0.35, 784., 784.),
        ],
    ),
    ("double", &[(0., 0.14, 660., 660.), (0.2, 0.2, 660., 660.)]),
];

fn sounds_dir() -> io::Result<PathBuf> {
    Ok(folder_in(&config_dir()?))
}

fn folder_in(config: &Path) -> PathBuf {
    config.join("pr00fview/audio")
}

/// A mono WAV of the notes, each dying away.
fn synthesize(notes: &[Note]) -> Vec<u8> {
    let seconds = notes.iter().map(|n| n.0 + n.1).fold(0., f32::max);
    let mut samples = vec![0f32; (seconds * RATE as f32) as usize];
    for &(start, length, from, to) in notes {
        let first = (start * RATE as f32) as usize;
        let count = (length * RATE as f32) as usize;
        let mut phase = 0f32;
        for (i, sample) in samples.iter_mut().skip(first).take(count).enumerate() {
            let done = i as f32 / count as f32;
            phase += TAU * (from + (to - from) * done) / RATE as f32;
            // A short rise keeps the start from clicking.
            let level = (i as f32 / 100.).min(1.) * (-5. * done).exp() * (1. - done);
            *sample += 0.5 * level * phase.sin();
        }
    }
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s.clamp(-1., 1.) * 32_767.) as i16).to_le_bytes())
        .collect();
    let size = data.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for field in [16u32, 0x0001_0001, RATE, RATE * 2, 0x0010_0002] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(data);
    wav
}

fn library_in(dir: &Path) -> io::Result<Library> {
    let built_in = dir.join("built-in");
    fs::create_dir_all(&built_in)?;
    let mut found = Library::default();
    for (name, notes) in BUILT_IN {
        let path = built_in.join(format!("{name}.wav"));
        if !path.is_file() {
            crate::preferences::write_atomic(&path, &synthesize(notes))?;
        }
        found.built_in.push(path);
    }
    match fs::read_dir(dir.join("custom")) {
        Ok(entries) => {
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|e| e == "wav") {
                    found.custom.push(path);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    found.custom.sort();
    Ok(found)
}

fn existing(path: &Path) -> io::Result<()> {
    if path.is_absolute() && path.is_file() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "no such audio file",
    ))
}

/// ffmpeg reading only local files. The `file:` prefix keeps a name from being taken for
/// an option or an address.
fn ffmpeg(source: &Path, before: &[&str]) -> io::Result<Command> {
    existing(source)?;
    let mut input = std::ffi::OsString::from("file:");
    input.push(source);
    let mut command = platform::program("ffmpeg");
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
        ])
        .args(before)
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .stdin(Stdio::null());
    Ok(command)
}

fn run(mut command: Command) -> io::Result<Vec<u8>> {
    let output = command.output().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::other("ffmpeg is not installed"),
        _ => e,
    })?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let line = said.lines().last().unwrap_or("ffmpeg failed");
    Err(io::Error::other(line.to_owned()))
}

fn waveform(path: &Path) -> io::Result<Waveform> {
    let mut command = ffmpeg(path, &["-t", LONGEST])?;
    let rate = DRAWN_RATE.to_string();
    command.args(["-ac", "1", "-ar", &rate, "-f", "s16le", "pipe:1"]);
    let bytes = run(command)?;
    let step = (DRAWN_RATE * Waveform::STEP / 1000) as usize * 2;
    let peaks: Vec<f32> = bytes
        .chunks(step)
        .map(|chunk| {
            let (samples, _) = chunk.as_chunks::<2>();
            let loudest = samples
                .iter()
                .map(|&s| i16::from_le_bytes(s).unsigned_abs());
            f32::from(loudest.max().unwrap_or(0)) / 32_768.
        })
        .collect();
    if peaks.is_empty() {
        return Err(io::Error::other("there is no audio in the file"));
    }
    let millis = bytes.len() as u64 / 2 * 1000 / DRAWN_RATE;
    Ok(Waveform { peaks, millis })
}

fn cut_in(
    dir: &Path,
    source: &Path,
    start: u64,
    end: u64,
    name: Option<&str>,
) -> io::Result<PathBuf> {
    let invalid = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_owned());
    if end <= start || end - start > MAX_MILLIS {
        return Err(invalid("a sound lasts at most 10 seconds"));
    }
    let target = match name {
        None => dir.join("preview.wav"),
        Some(name) => {
            let name = name.trim();
            if name.is_empty()
                || name.starts_with('.')
                || name.contains(['/', '\\'])
                || name.contains(char::is_control)
            {
                return Err(invalid("that name cannot be used"));
            }
            let target = dir.join("custom").join(format!("{name}.wav"));
            if target.exists() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            target
        }
    };
    let parent = target.parent().ok_or_else(|| invalid("no folder"))?;
    fs::create_dir_all(parent)?;
    let seconds = |millis: u64| format!("{}.{:03}", millis / 1000, millis % 1000);
    let (from, length) = (seconds(start), seconds(end - start));
    let mut command = ffmpeg(source, &["-ss", &from, "-t", &length])?;
    command
        .args(["-ac", "2", "-ar", "44100", "-c:a", "pcm_s16le", "-y"])
        .arg(&target);
    run(command)?;
    Ok(target)
}

fn remove_in(dir: &Path, path: &Path) -> io::Result<()> {
    if path.parent() != Some(&dir.join("custom")) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "only your own sounds can be deleted",
        ));
    }
    fs::remove_file(path)
}

#[cfg(unix)]
fn play_with(players: &[&str], path: &Path) -> io::Result<()> {
    for player in players {
        let run = platform::program(player)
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
    fn built_in_sounds_are_written_once_and_only_own_sounds_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let library = library_in(dir.path()).unwrap();
        assert_eq!(library.built_in.len(), 4);
        assert!(library.custom.is_empty());
        let bell = &library.built_in[0];
        assert!(fs::read(bell).unwrap().starts_with(b"RIFF"));
        assert!(remove_in(dir.path(), bell).is_err());
        assert!(bell.is_file());
    }

    /// The chosen sounds are a preference file called `sounds`, beside the folder.
    #[test]
    fn the_folder_of_sounds_does_not_collide_with_the_chosen_ones() {
        let config = tempfile::tempdir().unwrap();
        let chosen = config.path().join("pr00fview/sounds");
        crate::preferences::write_atomic(&chosen, b"finished=/a.oga\n").unwrap();
        let library = library_in(&folder_in(config.path())).unwrap();
        assert_eq!(library.built_in.len(), 4);
        assert_eq!(fs::read(&chosen).unwrap(), b"finished=/a.oga\n");
    }

    /// Needs ffmpeg; without it there is nothing to check.
    #[test]
    fn a_piece_of_a_sound_is_kept_under_its_name_and_never_over_another() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("skipped: ffmpeg is not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let bell = library_in(dir.path()).unwrap().built_in[0].clone();
        let whole = waveform(&bell).unwrap();
        assert!(whole.millis.abs_diff(900) < 30, "{}", whole.millis);
        let kept = cut_in(dir.path(), &bell, 100, 600, Some("mine")).unwrap();
        assert!(waveform(&kept).unwrap().millis.abs_diff(500) < 30);
        assert_eq!(
            library_in(dir.path()).unwrap().custom,
            std::slice::from_ref(&kept)
        );
        assert!(cut_in(dir.path(), &bell, 0, 500, Some("mine")).is_err());
        assert!(cut_in(dir.path(), &bell, 0, 500, Some("../out")).is_err());
        assert!(cut_in(dir.path(), &bell, 0, 10_001, None).is_err());
        remove_in(dir.path(), &kept).unwrap();
        assert!(!kept.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_file_or_player_is_an_error_and_the_next_player_is_tried() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(LocalSounds.play(Path::new("/no/such.oga")).is_err());
        assert!(LocalSounds.play(Path::new("Cargo.toml")).is_err());
        assert!(play_with(&["pr00fview-no-player", "true"], &here).is_ok());
        assert!(play_with(&["false", "true"], &here).is_err());
        assert!(play_with(&["pr00fview-no-player"], &here).is_err());
    }

    /// Whether it is heard depends on the computer; that it ends or says why does not.
    #[cfg(windows)]
    #[test]
    fn what_cannot_be_played_is_an_error() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(LocalSounds.play(Path::new(r"C:\no\such.wav")).is_err());
        assert!(LocalSounds.play(Path::new("Cargo.toml")).is_err());
        let refused = LocalSounds.play(&here).unwrap_err().to_string();
        assert!(refused.contains("WAV"), "{refused}");
    }
}

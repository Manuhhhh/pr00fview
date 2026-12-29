//! Images and videos through real files. Video needs FFmpeg and is skipped without it.
use pr00fview_core::ports::media::{MediaFiles, Playback, Progress, Silent};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use verify_core::media::LocalMedia;

fn ffmpeg_installed() -> bool {
    let found = Command::new("ffmpeg").arg("-version").output().is_ok();
    if !found {
        eprintln!("skipped: ffmpeg is not installed");
    }
    found
}

fn clip(folder: &Path, name: &str, sound: bool) -> PathBuf {
    let path = folder.join(name);
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-f", "lavfi", "-i"]);
    command.arg("testsrc=size=160x120:rate=10:duration=1");
    if sound {
        command.args(["-f", "lavfi", "-i", "sine=duration=1", "-shortest"]);
    }
    assert!(
        command
            .args(["-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    path
}

/// A shell script that stands in for `ffplay`.
#[cfg(unix)]
fn player(folder: &Path, script: &str) -> LocalMedia {
    use std::os::unix::fs::PermissionsExt;
    let path = folder.join("player.sh");
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    LocalMedia {
        ffplay: path.into(),
        ..LocalMedia::default()
    }
}

fn until(playback: &mut dyn Playback, done: impl Fn(&Progress) -> bool) -> (Progress, usize) {
    let start = Instant::now();
    let mut pictures = 0;
    loop {
        let progress = playback.poll();
        pictures += usize::from(progress.picture.is_some());
        if done(&progress) {
            return (progress, pictures);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "never happened");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_animated_gif_keeps_its_frames_and_their_delays() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("two.gif");
    let mut encoder = image::codecs::gif::GifEncoder::new(fs::File::create(&path).unwrap());
    for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
        let buffer = image::RgbaImage::from_pixel(3, 2, image::Rgba(color));
        let delay = image::Delay::from_saturating_duration(Duration::from_millis(200));
        encoder
            .encode_frame(image::Frame::from_parts(buffer, 0, 0, delay))
            .unwrap();
    }
    drop(encoder);
    let image = LocalMedia::default().image(&path).unwrap();
    assert!(!image.cut);
    assert_eq!(image.frames.len(), 2);
    assert_eq!(image.frames[0].delay, Duration::from_millis(200));
    assert_eq!(&image.frames[0].picture.bgra[..4], &[0, 0, 255, 255]);
}

#[test]
fn every_still_format_is_read_and_a_broken_one_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a.png", "a.jpg", "a.bmp", "a.webp", "a.gif"] {
        let path = folder.path().join(name);
        image::RgbImage::new(4, 2).save(&path).unwrap();
        let image = LocalMedia::default().image(&path).expect(name);
        assert_eq!(image.frames.len(), 1, "{name}");
        assert_eq!(image.frames[0].picture.width, 4, "{name}");
    }
    let broken = folder.path().join("broken.png");
    fs::write(&broken, "no").unwrap();
    assert!(LocalMedia::default().image(&broken).is_err());
}

#[test]
fn a_missing_program_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.mp4");
    fs::write(&path, "x").unwrap();
    let media = LocalMedia {
        ffprobe: "pr00fview-no-such-ffprobe".into(),
        ..LocalMedia::default()
    };
    let error = media.probe(&path).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert_eq!(error.to_string(), "pr00fview-no-such-ffprobe");
}

#[test]
fn a_playlist_cannot_reach_the_network() {
    if !ffmpeg_installed() {
        return;
    }
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let port = server.local_addr().unwrap().port();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("list.mp4");
    fs::write(
        &path,
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nhttp://127.0.0.1:{port}/a.ts\n"),
    )
    .unwrap();
    assert!(LocalMedia::default().probe(&path).is_err());
    assert!(server.accept().is_err(), "it connected");
}

#[test]
fn a_video_is_probed_and_gives_the_frame_of_a_moment() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    // A name FFmpeg would take for an option or a protocol.
    let path = clip(folder.path(), "-concat:a b.mp4", true);
    let media = LocalMedia::default();
    let video = media.probe(&path).unwrap();
    assert_eq!((video.width, video.height), (160, 120));
    assert!(video.audio);
    assert!((900..=1200).contains(&video.millis), "{}", video.millis);
    let picture = media.still(&path, &video, 500).unwrap();
    assert_eq!(picture.bgra.len(), 160 * 120 * 4);
}

#[test]
fn media_drains_frames_beyond_the_reported_duration() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "short.webm", false);
    let media = LocalMedia::default();
    let mut video = media.probe(&path).unwrap();
    video.millis = 1;
    let mut playback = media.play(&path, &video, 0).unwrap();
    let (last, pictures) = until(&mut *playback, |p| p.ended);
    assert!(last.failed.is_none());
    assert!(pictures > 1);
}

#[test]
fn a_video_without_sound_plays_to_its_end() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "mute.webm", false);
    let media = LocalMedia::default();
    let video = media.probe(&path).unwrap();
    assert!(!video.audio);
    let start = Instant::now();
    let mut playback = media.play(&path, &video, 0).unwrap();
    let (last, pictures) = until(&mut *playback, |p| p.ended);
    assert!(
        start.elapsed() >= Duration::from_millis(800),
        "not in real time"
    );
    assert!(pictures > 3, "{pictures}");
    assert_eq!(last.silent, None);
    assert_eq!(last.failed, None);
}

#[test]
fn playing_from_past_the_last_picture_ends_without_failing() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "end.webm", false);
    let media = LocalMedia::default();
    let video = media.probe(&path).unwrap();
    // Its last picture starts at 900 ms.
    let mut playback = media.play(&path, &video, 950).unwrap();
    let (last, _) = until(&mut *playback, |p| p.ended);
    assert_eq!(last.failed, None);
}

#[cfg(unix)]
#[test]
fn the_picture_follows_the_clock_of_the_sound() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "a.mp4", true);
    let args = folder.path().join("args");
    let sound = folder.path().join("sound");
    let media = player(
        folder.path(),
        &format!(
            "echo \"$@\" > '{}'\nwhile [ ! -e '{}' ]; do sleep 0.01; done\nprintf '   0.60 M-A:  0.000 fd=0\\r' >&2\nexec sleep 30",
            args.display(),
            sound.display()
        ),
    );
    let video = media.probe(&path).unwrap();
    let mut playback = media.play(&path, &video, 0).unwrap();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(playback.poll().millis, 0, "the sound has not started");
    fs::write(&sound, "").unwrap();
    let (heard, _) = until(&mut *playback, |p| p.millis >= 600);
    assert!(heard.millis < 900, "{}", heard.millis);
    thread::sleep(Duration::from_millis(600));
    assert!(playback.poll().millis < 900, "ran ahead of a stalled sound");
    let args = fs::read_to_string(args).unwrap();
    assert!(args.contains("-protocol_whitelist file"), "{args}");
}

#[cfg(unix)]
#[test]
fn dropping_a_playback_ends_its_processes() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "a.mp4", true);
    let pid = folder.path().join("pid");
    let media = player(
        folder.path(),
        &format!("echo $$ > '{}'\nexec sleep 30", pid.display()),
    );
    let video = media.probe(&path).unwrap();
    let mut playback = media.play(&path, &video, 0).unwrap();
    until(&mut *playback, |_| {
        fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n'))
    });
    let id = fs::read_to_string(&pid).unwrap().trim().to_owned();
    drop(playback);
    let alive = Command::new("kill").args(["-0", &id]).output().unwrap();
    assert!(!alive.status.success(), "the player is still running");
}

#[test]
fn without_a_player_the_picture_goes_on_and_says_why_it_is_silent() {
    if !ffmpeg_installed() {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let path = clip(folder.path(), "a.mp4", true);
    let media = LocalMedia {
        ffplay: "pr00fview-no-such-ffplay".into(),
        ..LocalMedia::default()
    };
    let video = media.probe(&path).unwrap();
    let mut playback = media.play(&path, &video, 0).unwrap();
    let (last, _) = until(&mut *playback, |p| p.ended);
    assert_eq!(
        last.silent,
        Some(Silent::Missing("pr00fview-no-such-ffplay".into()))
    );
}

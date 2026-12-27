//! Images decoded here; videos through FFmpeg's programs: `ffmpeg` for the frames and
//! `ffplay` for the sound, which is also the clock the picture follows.
use crate::{picture, platform};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, Limits};
use pr00fview_core::{
    domain::media::frame_size,
    ports::{
        media::{Image, MediaFiles, Playback, Progress, Silent, Still, Video},
        picture::Picture,
    },
};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, BufRead, BufReader, Cursor, Read},
    path::Path,
    process::{Child, ChildStderr, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

/// All the frames of an animation together; what passes it is left out.
const MAX_ANIMATION_BYTES: usize = 256 * 1024 * 1024;
/// Decoded frames waiting to be shown; the decoder waits when they are these many.
const AHEAD: usize = 4;
const FASTEST: f64 = 30.;
/// How long past its last report the sound is taken to have gone on.
const COASTING: Duration = Duration::from_millis(250);
/// A player that says nothing for this long is not followed.
const SPEAKS_WITHIN: Duration = Duration::from_secs(5);

pub struct LocalMedia {
    pub ffmpeg: OsString,
    pub ffprobe: OsString,
    pub ffplay: OsString,
}

impl Default for LocalMedia {
    fn default() -> Self {
        Self {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            ffplay: "ffplay".into(),
        }
    }
}

impl MediaFiles for LocalMedia {
    fn image(&self, path: &Path) -> io::Result<Image> {
        let bytes = picture::read(path)?;
        let still = |picture| Image {
            frames: vec![Still {
                picture,
                delay: Duration::ZERO,
            }],
            cut: false,
        };
        let format = image::guess_format(&bytes).map_err(io::Error::other)?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(picture::MAX_SOURCE_SIDE);
        limits.max_image_height = Some(picture::MAX_SOURCE_SIDE);
        let animation = match format {
            ImageFormat::Gif => {
                let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(&bytes[..]))
                    .map_err(io::Error::other)?;
                decoder.set_limits(limits).map_err(io::Error::other)?;
                Some(animated(decoder)?)
            }
            ImageFormat::WebP => {
                let mut decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes[..]))
                    .map_err(io::Error::other)?;
                decoder.set_limits(limits).map_err(io::Error::other)?;
                match decoder.has_animation() {
                    true => Some(animated(decoder)?),
                    false => None,
                }
            }
            _ => None,
        };
        match animation {
            Some(animation) if !animation.frames.is_empty() => Ok(animation),
            _ => picture::decode(bytes).map(still),
        }
    }

    fn probe(&self, path: &Path) -> io::Result<Video> {
        let mut command = platform::program(&self.ffprobe);
        command.args(["-v", "error", "-protocol_whitelist", "file"]);
        command.args(["-print_format", "json", "-show_format", "-show_streams"]);
        command.arg(local(path)?);
        let out = output(&mut command, &self.ffprobe)?;
        video(&out).ok_or_else(|| io::Error::other("no video in this file"))
    }

    fn still(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Picture> {
        let mut command = self.decoder(path, video, millis)?;
        command.args(["-frames:v", "1"]).args(RAW);
        let bgra = output(&mut command, &self.ffmpeg)?;
        if bgra.len() != frame_bytes(video) {
            return Err(io::Error::other("no frame at that moment"));
        }
        Ok(Picture {
            width: video.width,
            height: video.height,
            bgra,
        })
    }

    fn play(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Box<dyn Playback>> {
        let video = *video;
        let fps = format!(",fps={}", video.fps);
        let mut command = self.decoder(path, &video, millis)?;
        // The second filter replaces the first one.
        command.arg("-vf").arg(scale(&video) + &fps).args(RAW);
        let mut decoder = Process::start(&mut command, &self.ffmpeg, Stdio::piped())?;
        let mut pixels = decoder.0.stdout.take().expect("piped");
        let complaint = last_line(decoder.0.stderr.take().expect("piped"));
        let (send, frames) = sync_channel(AHEAD);
        thread::spawn(move || {
            for at in 0u64.. {
                let mut bgra = vec![0; frame_bytes(&video)];
                if pixels.read_exact(&mut bgra).is_err() {
                    break;
                }
                let time = millis + (at as f64 * 1000. / video.fps) as u64;
                let picture = Picture {
                    width: video.width,
                    height: video.height,
                    bgra,
                };
                if send.send((time, picture)).is_err() {
                    break;
                }
            }
        });
        let mut playing = Playing {
            _decoder: decoder,
            complaint,
            frames,
            next: None,
            decoded: false,
            drained: false,
            sound: None,
            silent: None,
            from: millis,
            began: None,
            position: millis,
        };
        if video.audio {
            match self.sound(path, &video, millis) {
                Ok(sound) => playing.sound = Some(sound),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    playing.silent = Some(Silent::Missing(e.to_string()));
                }
                Err(e) => playing.silent = Some(Silent::Failed(e.to_string())),
            }
        }
        Ok(Box::new(playing))
    }
}

/// How `ffmpeg` writes frames to its output.
const RAW: [&str; 5] = ["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"];

impl LocalMedia {
    fn decoder(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Command> {
        let mut command = platform::program(&self.ffmpeg);
        command.args(["-v", "error", "-nostdin", "-protocol_whitelist", "file"]);
        command.arg("-ss").arg(seconds(millis));
        command.arg("-i").arg(local(path)?);
        command.args(["-map", "0:V:0", "-an", "-sn", "-vf"]);
        command.arg(scale(video));
        Ok(command)
    }

    fn sound(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Sound> {
        let mut command = platform::program(&self.ffplay);
        command.args(["-nodisp", "-autoexit", "-vn", "-sn", "-stats"]);
        command.args(["-loglevel", "error", "-protocol_whitelist", "file"]);
        command.arg("-ss").arg(seconds(millis));
        command.arg("-i").arg(local(path)?);
        let mut player = Process::start(&mut command, &self.ffplay, Stdio::null())?;
        let report = player.0.stderr.take().expect("piped");
        let heard = Arc::new(Mutex::new(Heard::default()));
        let told = heard.clone();
        let start = video.start_millis;
        thread::spawn(move || {
            for line in BufReader::new(report).split(b'\r') {
                let Ok(line) = line else {
                    break;
                };
                let line = String::from_utf8_lossy(&line);
                let mut heard = told.lock().unwrap_or_else(|e| e.into_inner());
                match clock(&line) {
                    Some(clock) => {
                        let millis = ((clock * 1000.) as u64).saturating_sub(start);
                        // A stalled clock keeps the time it was first said.
                        if heard.clock.is_none_or(|(last, _)| last != millis) {
                            heard.clock = Some((millis, Instant::now()));
                        }
                    }
                    None => {
                        if let Some(said) = complaint(&line) {
                            heard.complaint = said.to_owned();
                        }
                    }
                }
            }
            told.lock().unwrap_or_else(|e| e.into_inner()).over = true;
        });
        Ok(Sound {
            _player: player,
            heard,
            asked: Instant::now(),
        })
    }
}

/// The master clock of a status line of `ffplay`, such as `   1.23 M-A:  0.000 ...`.
fn clock(line: &str) -> Option<f64> {
    let mut words = line.split_whitespace();
    let seconds: f64 = words.next()?.parse().ok()?;
    let kind = words.next()?;
    (kind.starts_with("M-A") && seconds.is_finite()).then_some(seconds.max(0.))
}

/// What a line of `ffplay` complains about, when it is not its status or the codes that
/// redraw it.
fn complaint(line: &str) -> Option<&str> {
    let said = line.trim();
    let noise = said.is_empty() || said.starts_with('\u{1b}') || said.contains(" fd=");
    (!noise).then_some(said)
}

/// The path as FFmpeg takes it for a file, whatever its name looks like.
fn local(path: &Path) -> io::Result<OsString> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut named = OsString::from("file:");
    named.push(path);
    Ok(named)
}

fn seconds(millis: u64) -> String {
    format!("{}.{:03}", millis / 1000, millis % 1000)
}

fn scale(video: &Video) -> String {
    format!("scale={}:{}", video.width, video.height)
}

fn frame_bytes(video: &Video) -> usize {
    video.width as usize * video.height as usize * 4
}

fn missing(error: io::Error, program: &OsStr) -> io::Error {
    match error.kind() {
        io::ErrorKind::NotFound => {
            io::Error::new(io::ErrorKind::NotFound, program.to_string_lossy())
        }
        _ => error,
    }
}

fn output(command: &mut Command, program: &OsStr) -> io::Result<Vec<u8>> {
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| missing(e, program))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let why = why.trim().lines().last().unwrap_or("it failed");
        return Err(io::Error::other(why.to_owned()));
    }
    Ok(out.stdout)
}

fn video(json: &[u8]) -> Option<Video> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let streams = value["streams"].as_array()?;
    let stream = streams.iter().find(|s| {
        s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_u64() != Some(1)
    })?;
    let side = |name: &str| {
        u32::try_from(stream[name].as_u64()?)
            .ok()
            .filter(|n| *n > 0)
    };
    let (mut width, mut height) = (side("width")?, side("height")?);
    // Raw frames carry no pixel aspect ratio. Convert to square pixels along
    // the encoded horizontal axis before accounting for display rotation.
    if let Some((num, den)) = stream["sample_aspect_ratio"]
        .as_str()
        .and_then(|s| s.split_once(':'))
        && let (Ok(num), Ok(den)) = (num.parse::<u32>(), den.parse::<u32>())
        && num > 0
        && den > 0
    {
        width = (f64::from(width) * f64::from(num) / f64::from(den)).round() as u32;
    }
    // `ffmpeg` turns the frames of a video recorded sideways.
    let turned = stream["side_data_list"].as_array().is_some_and(|data| {
        data.iter()
            .any(|d| d["rotation"].as_i64().is_some_and(|r| r.abs() % 180 == 90))
    });
    if turned {
        std::mem::swap(&mut width, &mut height);
    }
    let (width, height) = frame_size(width, height);
    let rate = |name: &str| {
        let (frames, over) = stream[name].as_str()?.split_once('/')?;
        let rate = frames.parse::<f64>().ok()? / over.parse::<f64>().ok()?;
        (rate.is_finite() && rate >= 1.).then_some(rate)
    };
    let time = |value: &serde_json::Value| {
        let seconds: f64 = value.as_str()?.parse().ok()?;
        (seconds.is_finite() && seconds >= 0.).then_some((seconds * 1000.) as u64)
    };
    Some(Video {
        width,
        height,
        fps: rate("avg_frame_rate").unwrap_or(FASTEST).min(FASTEST),
        millis: time(&value["format"]["duration"]).unwrap_or(0),
        start_millis: time(&value["format"]["start_time"]).unwrap_or(0),
        audio: streams.iter().any(|s| s["codec_type"] == "audio"),
    })
}

fn animated<'a>(decoder: impl AnimationDecoder<'a>) -> io::Result<Image> {
    let (mut frames, mut held, mut cut) = (Vec::new(), 0, false);
    for frame in decoder.into_frames() {
        let frame = frame.map_err(io::Error::other)?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let millis = numerator / denominator.max(1);
        // As browsers do: a delay too short to be seen is a tenth of a second.
        let millis = if millis <= 10 { 100 } else { millis };
        let mut buffer = frame.into_buffer();
        let (width, height) = buffer.dimensions();
        if width.max(height) > picture::MAX_SIDE {
            buffer = image::DynamicImage::ImageRgba8(buffer)
                .thumbnail(picture::MAX_SIDE, picture::MAX_SIDE)
                .into_rgba8();
        }
        let (width, height) = buffer.dimensions();
        let mut bgra = buffer.into_raw();
        held += bgra.len();
        if held > MAX_ANIMATION_BYTES {
            cut = true;
            break;
        }
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        frames.push(Still {
            picture: Picture {
                width,
                height,
                bgra,
            },
            delay: Duration::from_millis(millis.into()),
        });
    }
    Ok(Image { frames, cut })
}

/// A child that does not outlive what holds it.
struct Process(Child);

impl Process {
    fn start(command: &mut Command, program: &OsStr, stdout: Stdio) -> io::Result<Self> {
        command
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(Stdio::piped());
        platform::spawn_written(command)
            .map(Self)
            .map_err(|e| missing(e, program))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Already gone is as good.
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

/// The last thing a program said, read as it says it so it never waits for a reader.
fn last_line(stderr: ChildStderr) -> Arc<Mutex<String>> {
    let kept = Arc::new(Mutex::new(String::new()));
    let told = kept.clone();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else {
                break;
            };
            *told.lock().unwrap_or_else(|e| e.into_inner()) = line;
        }
    });
    kept
}

#[derive(Default)]
struct Heard {
    /// The last time the sound said it was at, and when it said it.
    clock: Option<(u64, Instant)>,
    complaint: String,
    over: bool,
}

struct Sound {
    _player: Process,
    heard: Arc<Mutex<Heard>>,
    asked: Instant,
}

struct Playing {
    _decoder: Process,
    complaint: Arc<Mutex<String>>,
    frames: Receiver<(u64, Picture)>,
    next: Option<(u64, Picture)>,
    decoded: bool,
    drained: bool,
    sound: Option<Sound>,
    silent: Option<Silent>,
    from: u64,
    /// The moment and position the clock of this machine counts from, without sound.
    began: Option<(Instant, u64)>,
    position: u64,
}

impl Playing {
    /// Where the sound is; where the clock of this machine is once there is none to follow.
    fn now(&mut self) -> (u64, bool) {
        if let Some(sound) = &self.sound {
            let heard = sound.heard.lock().unwrap_or_else(|e| e.into_inner());
            match heard.clock {
                Some((millis, at)) if !heard.over => {
                    return (millis + at.elapsed().min(COASTING).as_millis() as u64, true);
                }
                Some((millis, at)) => {
                    // It ended before the picture did.
                    self.began = Some((at, millis));
                }
                None if heard.over => {
                    self.silent = Some(Silent::Failed(heard.complaint.clone()));
                }
                None if sound.asked.elapsed() > SPEAKS_WITHIN => {}
                None => return (self.from, true),
            }
            drop(heard);
            if self.silent.is_some() {
                self.sound = None;
            }
        }
        if !self.decoded {
            return (self.from, false);
        }
        let (at, from) = *self.began.get_or_insert((Instant::now(), self.from));
        (from + at.elapsed().as_millis() as u64, false)
    }

    fn receive(&mut self) {
        if self.next.is_none() {
            match self.frames.try_recv() {
                Ok(frame) => {
                    self.next = Some(frame);
                    self.decoded = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.drained = true,
            }
        }
    }
}

impl Playback for Playing {
    fn poll(&mut self) -> Progress {
        self.receive();
        let (now, hearing) = self.now();
        // Container duration is an estimate. Capping the clock there can strand
        // a later frame forever and prevent the decoder from draining.
        self.position = self.position.max(now);
        let mut picture = None;
        while let Some((_, frame)) = self.next.take_if(|(time, _)| *time <= self.position) {
            picture = Some(frame);
            self.receive();
        }
        let sounding = hearing
            && (self.sound.as_ref())
                .is_some_and(|s| !s.heard.lock().unwrap_or_else(|e| e.into_inner()).over);
        let shown = self.drained && self.next.is_none();
        let ended = shown && !sounding;
        // Past the last picture, as with a longer sound, there is nothing to decode: that
        // is the end, unless FFmpeg says why it could not.
        let failed = (shown && !self.decoded).then(|| {
            let why = self.complaint.lock().unwrap_or_else(|e| e.into_inner());
            why.clone()
        });
        let failed = failed.filter(|why| self.from == 0 || !why.is_empty());
        Progress {
            picture,
            millis: self.position,
            ended,
            silent: self.silent.clone(),
            failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anamorphic_frames_use_square_pixels_before_rotation() {
        let mut probe = serde_json::json!({"streams": [{
            "codec_type": "video", "width": 720, "height": 576,
            "sample_aspect_ratio": "16:15"
        }]});
        let size = |probe: &serde_json::Value| {
            let v = video(probe.to_string().as_bytes()).unwrap();
            (v.width, v.height)
        };
        assert_eq!(size(&probe), (768, 576));
        probe["streams"][0]["side_data_list"] = serde_json::json!([{"rotation": -90}]);
        // Rotating the 768 by 576 display frame puts its long side over the 720px cap.
        assert_eq!(size(&probe), (540, 720));
        probe["streams"][0]["sample_aspect_ratio"] = "0:1".into();
        assert_eq!(size(&probe), (576, 720));
    }

    #[test]
    fn only_a_status_line_of_the_sound_gives_its_clock() {
        assert_eq!(clock("   1.23 M-A:  0.000 fd=   0"), Some(1.23));
        assert_eq!(clock("    nan M-A:  0.000 fd=   0"), None);
        assert_eq!(clock("1.0 something"), None);
        assert_eq!(clock("  -0.04 M-A:  0.000 fd=   0"), Some(0.));
    }

    #[test]
    fn redrawing_the_status_line_is_not_a_complaint() {
        for line in ["\u{1b}[2K", "    nan    :  0.000 fd=   0 aq=    0KB", " "] {
            assert_eq!(complaint(line), None, "{line:?}");
        }
        assert_eq!(complaint("No such device\n"), Some("No such device"));
    }
}

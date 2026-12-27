//! Showing images and playing videos. Every call but [`Playback::poll`] blocks.
use super::picture::Picture;
use std::{io, path::Path, time::Duration};

pub struct Still {
    pub picture: Picture,
    pub delay: Duration,
}

/// One frame for a still image, several for an animated one.
pub struct Image {
    pub frames: Vec<Still>,
    /// The animation was too large to be held whole, and ends early.
    pub cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Video {
    /// The size frames are decoded to.
    pub width: u32,
    pub height: u32,
    /// The rate frames are decoded at.
    pub fps: f64,
    pub millis: u64,
    /// The time the file gives its own beginning.
    pub start_millis: u64,
    pub audio: bool,
}

/// Why a video that has sound plays without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Silent {
    /// The program that plays it is not installed.
    Missing(String),
    Failed(String),
}

pub struct Progress {
    /// The frame now due, when it changed.
    pub picture: Option<Picture>,
    pub millis: u64,
    pub ended: bool,
    pub silent: Option<Silent>,
    pub failed: Option<String>,
}

/// A video playing. Dropping it ends its processes.
pub trait Playback: Send {
    /// What is due now. Never blocks.
    fn poll(&mut self) -> Progress;
}

/// A program that is not installed is an [`io::ErrorKind::NotFound`] whose message is its name.
pub trait MediaFiles: Send + Sync {
    fn image(&self, path: &Path) -> io::Result<Image>;
    fn probe(&self, path: &Path) -> io::Result<Video>;
    /// The frame at `millis`, for a video that is paused.
    fn still(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Picture>;
    fn play(&self, path: &Path, video: &Video, millis: u64) -> io::Result<Box<dyn Playback>>;
}

//! What each system does its own way. Whatever a system cannot do yet is refused with
//! `Unsupported`, never done by halves.
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::*;

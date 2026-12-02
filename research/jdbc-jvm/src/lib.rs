//! A JDBC-focused Java 17 runtime foundation. Driver execution is not yet supported.
#![forbid(unsafe_code)]

pub mod classfile;
pub mod jar;
pub mod sql;
pub mod vm;

use std::fmt;

/// Structured diagnostics; unsupported behavior never produces fake success.
#[derive(Debug)]
pub enum Error {
    Format(String),
    Version {
        major: u16,
        minor: u16,
    },
    Unsupported {
        class: String,
        method: String,
        offset: usize,
        feature: String,
    },
    Io(std::io::Error),
    Zip(zip::result::ZipError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(s) => write!(f, "invalid runtime input: {s}"),
            Self::Version { major, minor } => write!(
                f,
                "unsupported class version {major}.{minor}; target is Java 17 (61), preview disabled"
            ),
            Self::Unsupported {
                class,
                method,
                offset,
                feature,
            } => write!(
                f,
                "unsupported feature: class={class} method={method} offset={offset} feature={feature}"
            ),
            Self::Io(e) => e.fmt(f),
            Self::Zip(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        Self::Zip(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Format(message.into())
}

use std::path::PathBuf;

/// Every failure this crate can report. Malformed inputs never panic; they surface as one of these.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("malformed zip {path}: {reason}")]
    MalformedZip { path: PathBuf, reason: String },

    #[error("zip entry {entry} in {path}: unsupported compression method {method}")]
    UnsupportedCompression {
        path: PathBuf,
        entry: String,
        method: u16,
    },

    #[error("zip entry {entry} in {path} is encrypted")]
    EncryptedEntry { path: PathBuf, entry: String },

    #[error("zip entry {entry} in {path}: inflate failed: {reason}")]
    Inflate {
        path: PathBuf,
        entry: String,
        reason: String,
    },

    #[error("malformed class file at offset {offset}: {reason}")]
    MalformedClass { offset: usize, reason: String },

    #[error("malformed signature {signature:?} at {position}: {reason}")]
    MalformedSignature {
        signature: String,
        position: usize,
        reason: &'static str,
    },

    #[error("malformed protobuf at offset {offset}: {reason}")]
    MalformedProtobuf { offset: usize, reason: String },

    #[error("malformed Kotlin metadata: {0}")]
    MalformedMetadata(String),

    /// Any of the above, attributed to a file (`root!/path`).
    #[error("{file}: {source}")]
    InFile {
        file: String,
        #[source]
        source: Box<Error>,
    },
}

impl Error {
    pub fn in_file(self, file: impl Into<String>) -> Error {
        Error::InFile {
            file: file.into(),
            source: Box::new(self),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

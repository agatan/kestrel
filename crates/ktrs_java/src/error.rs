use std::fmt;

/// Why a Java class could not be loaded. Mirrors upstream, which fails loudly
/// (`IllegalStateException("Could not read class")`) instead of producing a partial model.
#[derive(Debug)]
pub enum Error {
    /// Class file / classpath level failure.
    Jvm(ktrs_jvm::Error),
    /// Signature or descriptor not accepted by `BinaryClassSignatureParser`.
    MalformedSignature {
        signature: String,
        reason: &'static str,
    },
    /// Class file structurally valid but inconsistent with itself (e.g. a type annotation path
    /// that does not fit the annotated type, more `MethodParameters` than parameters).
    InconsistentClassFile { class: String, reason: String },
    /// A Java source file could not be read.
    Io {
        path: String,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Jvm(e) => write!(f, "{e}"),
            Error::MalformedSignature { signature, reason } => {
                write!(f, "malformed signature `{signature}`: {reason}")
            }
            Error::InconsistentClassFile { class, reason } => {
                write!(f, "inconsistent class file {class}: {reason}")
            }
            Error::Io { path, source } => write!(f, "cannot read {path}: {source}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Jvm(e) => Some(e),
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<ktrs_jvm::Error> for Error {
    fn from(e: ktrs_jvm::Error) -> Self {
        Error::Jvm(e)
    }
}

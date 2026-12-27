use serde::Serialize;

/// Fixed error codes. The Korean sentence is for people, the code is for programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Code {
    #[serde(rename = "E_BAD_PARAMS")]
    BadParams,
    #[serde(rename = "E_NOT_FOUND")]
    NotFound,
    /// The file or the blank is not what the caller read before: list again.
    #[serde(rename = "E_CONFLICT")]
    Conflict,
    /// A kind of document or place this tool does not change.
    #[serde(rename = "E_UNSUPPORTED")]
    Unsupported,
    #[serde(rename = "E_TOO_LARGE")]
    TooLarge,
    /// The file breaks its own format.
    #[serde(rename = "E_BROKEN_FILE")]
    BrokenFile,
    /// The finished copy failed the check, so nothing was saved.
    #[serde(rename = "E_CHECK_FAILED")]
    CheckFailed,
    /// It took longer than one document may take.
    #[serde(rename = "E_TIMEOUT")]
    Timeout,
    #[serde(rename = "E_FAILED")]
    Failed,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::BadParams => "E_BAD_PARAMS",
            Code::NotFound => "E_NOT_FOUND",
            Code::Conflict => "E_CONFLICT",
            Code::Unsupported => "E_UNSUPPORTED",
            Code::TooLarge => "E_TOO_LARGE",
            Code::BrokenFile => "E_BROKEN_FILE",
            Code::CheckFailed => "E_CHECK_FAILED",
            Code::Timeout => "E_TIMEOUT",
            Code::Failed => "E_FAILED",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Error {
    pub code: Code,
    pub message_ko: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(code: Code, message_ko: impl Into<String>) -> Self {
        Error { code, message_ko: message_ko.into(), details: Vec::new() }
    }
    pub fn with(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
    pub fn broken(what: impl Into<String>) -> Self {
        Error::new(Code::BrokenFile, format!("문서가 깨져 있습니다: {}", what.into()))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message_ko)?;
        for d in &self.details {
            write!(f, "\n  - {d}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Error {}

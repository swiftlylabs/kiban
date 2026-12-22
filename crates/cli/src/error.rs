use std::error::Error as StdError;
use std::fmt;

#[derive(Debug)]
pub enum Error {
    Usage {
        message: String,
        command: Option<String>,
    },
    Exit {
        code: u8,
        message: Option<String>,
    },
    Failed(Box<dyn StdError + Send + Sync>),
}

impl Error {
    pub fn usage(message: impl Into<String>) -> Self {
        Self::Usage {
            message: message.into(),
            command: None,
        }
    }

    pub fn exit(code: u8) -> Self {
        Self::Exit {
            code,
            message: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage { message, .. } => f.write_str(message),
            Self::Exit {
                message: Some(message),
                ..
            } => f.write_str(message),
            Self::Exit { code, .. } => write!(f, "exit status {code}"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl<E: StdError + Send + Sync + 'static> From<E> for Error {
    fn from(error: E) -> Self {
        Self::Failed(Box::new(error))
    }
}

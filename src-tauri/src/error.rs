use serde::Serialize;

/// Top-level error surfaced to the frontend / CLI.
#[derive(Debug, thiserror::Error)]
pub enum XvvError {
    #[error("network: {0}")]
    Network(String),
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("crypto: {0}")]
    Crypto(String),
    #[error("config: {0}")]
    Config(String),
}

impl Serialize for XvvError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let (kind, message) = match self {
            XvvError::Network(m) => ("network", m),
            XvvError::Protocol(m) => ("protocol", m),
            XvvError::Crypto(m) => ("crypto", m),
            XvvError::Config(m) => ("config", m),
        };
        let mut s = serializer.serialize_struct("XvvError", 2)?;
        s.serialize_field("kind", kind)?;
        s.serialize_field("message", message)?;
        s.end()
    }
}

impl From<std::io::Error> for XvvError {
    fn from(e: std::io::Error) -> Self {
        XvvError::Network(e.to_string())
    }
}

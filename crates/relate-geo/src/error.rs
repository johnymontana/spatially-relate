//! The crate's one error type: typed variants, no stringly errors at module
//! boundaries. Packages render the `Display` text on stderr, the one
//! channel the host renders (plan §7.2's child contract).

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid WKT: {0}")]
    Wkt(String),

    #[error("unsupported CRS: {0}")]
    Crs(String),

    #[error("geometry has {vertices} vertices, over the {cap} vertex cap (feature '{key}')")]
    VertexCap {
        key: String,
        vertices: usize,
        cap: usize,
    },

    #[error("empty geometry (feature '{0}')")]
    EmptyGeometry(String),

    #[error("H3: {0}")]
    H3(String),

    #[error("invalid identifier '{0}': expected [A-Za-z_][A-Za-z0-9_]*")]
    Ident(String),

    #[error("{0}")]
    Msg(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn msg(text: impl Into<String>) -> Self {
        Self::Msg(text.into())
    }
}

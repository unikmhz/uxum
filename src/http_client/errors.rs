//! HTTP client - error type.

use thiserror::Error;

use crate::errors::IoError;
#[cfg(feature = "spiffe")]
use crate::spiffe::SpiffeError;

/// Error type used in HTTP client subsystem.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum HttpClientError {
    /// HTTP client error.
    #[error("HTTP client error: {0}")]
    Reqwest(#[from] reqwest::Error),
    /// Invalid extra header in configuration.
    ///
    /// The header value is deliberately left out of the message, as it may be a secret.
    #[error("Invalid extra header `{name}`: {source}")]
    InvalidHeader {
        /// Name of the header, as written in configuration.
        name: String,
        /// Underlying error.
        source: ::http::Error,
    },
    /// Error loading TLS identity.
    #[error("Error loading TLS identity: {0}")]
    IdentityLoad(IoError),
    /// Error configuring SPIFFE.
    #[cfg(feature = "spiffe")]
    #[error("Error configuring SPIFFE: {0}")]
    Spiffe(#[from] SpiffeError),
}

impl HttpClientError {
    /// Generate new [`HttpClientError::IdentityLoad`] error.
    pub fn identity_load(err: impl Into<IoError>) -> Self {
        Self::IdentityLoad(err.into())
    }
}

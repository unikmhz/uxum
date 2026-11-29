//! Application configuration structures.

use std::{collections::HashMap, marker::PhantomData};

use config::Source as _;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    apidoc::ApiDocBuilder,
    auth::AuthConfig,
    builder::server::ServerBuilder,
    http_client::HttpClientConfig,
    layers::{
        cors::CorsConfig,
        rate::{HandlerRateLimitConfig, deserialize_rate_limits},
        timeout::HandlerTimeoutConfig,
    },
    logging::LoggingConfig,
    metrics::{MetricsBuilder, MetricsState},
    probes::ProbeConfig,
    runtime::RuntimeConfig,
    secrets::{SecretError, SecretProvider, decrypt_tree},
    telemetry::TelemetryConfig,
    tracing::TracingConfig,
};

/// Root container for app configuration.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[non_exhaustive]
pub struct ServiceConfig<C = ()>
where
    C: Clone + std::fmt::Debug,
{
    /// Application configuration.
    #[serde(flatten)]
    pub app: AppConfig,
    /// Server configuration.
    #[serde(default = "ServiceConfig::<C>::default_servers")]
    pub servers: Vec<ServerBuilder>,
    /// Service-specific configuration.
    #[serde(flatten)]
    pub service: C,
}

impl<C> Default for ServiceConfig<C>
where
    C: Clone + std::fmt::Debug + PartialEq + Default,
{
    fn default() -> Self {
        Self {
            app: AppConfig::default(),
            servers: ServiceConfig::<C>::default_servers(),
            service: C::default(),
        }
    }
}

impl<C> ServiceConfig<C>
where
    C: Clone + std::fmt::Debug,
{
    fn default_servers() -> Vec<ServerBuilder> {
        vec![Default::default()]
    }

    /// Create builder for service configuration.
    pub fn builder() -> ServiceConfigBuilder<C> {
        ServiceConfigBuilder::new()
    }
}

/// Top-level service configuration error type.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ServiceConfigError {
    /// Configuration builder error
    #[error(transparent)]
    Config(#[from] config::ConfigError),
    /// Unable to decrypt an encrypted configuration value
    #[error(transparent)]
    Secret(#[from] SecretError),
}

/// Builder for service configuration.
#[must_use]
pub struct ServiceConfigBuilder<C>
where
    C: Clone + std::fmt::Debug,
{
    builder: config::ConfigBuilder<config::builder::DefaultState>,
    secret_providers: Vec<Box<dyn SecretProvider>>,
    _type: PhantomData<C>,
}

impl<C> ServiceConfigBuilder<C>
where
    C: Clone + std::fmt::Debug,
{
    /// Alternative method to construct a service configuration builder.
    pub fn new() -> Self {
        Self {
            builder: config::Config::builder(),
            secret_providers: Vec::new(),
            _type: PhantomData,
        }
    }
}

impl<C> Default for ServiceConfigBuilder<C>
where
    C: Clone + std::fmt::Debug,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<C> ServiceConfigBuilder<C>
where
    C: Clone + std::fmt::Debug + for<'de> Deserialize<'de>,
{
    /// Try to build configuration object from preconfigured sources.
    ///
    /// This method will do all the I/O necessary to load the configuration.
    ///
    /// See [`config::builder::ConfigBuilder::build`].
    ///
    /// String values of the form `ENC[scheme:payload]` are decrypted using providers added with
    /// [`Self::with_secret_provider`].
    ///
    /// # Errors
    ///
    /// Returns `Err` if some configuration loading or decryption was unsuccessful.
    pub fn build(self) -> Result<ServiceConfig<C>, ServiceConfigError> {
        let table = self.builder.build()?.collect()?;
        let mut root = config::Value::new(None, config::ValueKind::Table(table));
        decrypt_tree(&mut root, &self.secret_providers, "")?;
        root.try_deserialize().map_err(Into::into)
    }

    /// Add a provider that decrypts configuration values of the form `ENC[scheme:payload]`,
    /// where `scheme` is [`SecretProvider::scheme`].
    pub fn with_secret_provider(mut self, provider: impl SecretProvider + 'static) -> Self {
        self.secret_providers.push(Box::new(provider));
        self
    }

    /// Add a custom object implementing [`Source`] trait as a source of service configuration.
    ///
    /// [`Source`]: config::Source
    pub fn with_source<T>(mut self, source: T) -> Self
    where
        T: config::Source + Send + Sync + 'static,
    {
        self.builder = self.builder.add_source(source);
        self
    }

    /// Add file as a source of service configuration.
    pub fn with_file(self, name: impl AsRef<str>) -> Self {
        self.with_source(config::File::with_name(name.as_ref()))
    }

    /// Add environment variables as a source of service configuration.
    pub fn with_env(self, prefix: impl AsRef<str>) -> Self {
        self.with_source(
            config::Environment::with_prefix(prefix.as_ref())
                .separator("__")
                .prefix_separator("__"),
        )
    }
}

/// Top-level application configuration.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[non_exhaustive]
pub struct AppConfig {
    /// Tokio runtime configuration.
    #[serde(default)]
    pub runtime: RuntimeConfig,
    /// Logging configuration.
    #[serde(default)]
    pub logging: LoggingConfig,
    /// Tracing configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracing: Option<TracingConfig>,
    /// Individual handler configuration.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub handlers: HashMap<String, HandlerConfig>,
    /// API doc configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_doc: Option<ApiDocBuilder>,
    /// Metrics configuration.
    #[serde(
        default = "AppConfig::default_metrics",
        skip_serializing_if = "Option::is_none"
    )]
    pub metrics: Option<MetricsBuilder>,
    /// Probes and maintenance mode configuration.
    #[serde(default)]
    pub probes: ProbeConfig,
    /// Authentication and authorization back-end configuration.
    #[serde(default)]
    pub auth: AuthConfig,
    /// [`reqwest`] HTTP client configuration.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub http_clients: HashMap<String, HttpClientConfig>,
    /// OpenTelemetry configuration common for logging, metrics and tracing.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    /// Short application name.
    #[serde(skip)]
    pub app_name: Option<String>,
    /// Application version.
    #[serde(skip)]
    pub app_version: Option<String>,
    /// Metrics state to pass into app builder.
    #[serde(skip)]
    pub metrics_state: Option<MetricsState>,
}

impl AppConfig {
    /// Default value for [`Self::metrics`].
    #[must_use]
    #[inline]
    fn default_metrics() -> Option<MetricsBuilder> {
        Some(MetricsBuilder::default())
    }

    /// Set short name of an application.
    ///
    /// Whitespace is not allowed, as this value is used in Server: HTTP header, among other
    /// things.
    pub fn with_app_name(&mut self, app_name: impl ToString) -> &mut Self {
        // TODO: maybe check for value correctness?
        self.app_name = Some(app_name.to_string());
        self
    }

    /// Set application version.
    ///
    /// Preferably in semver format. Whitespace is not allowed, as this value is used in Server:
    /// HTTP header, among other things.
    pub fn with_app_version(&mut self, app_version: impl ToString) -> &mut Self {
        // TODO: maybe check for value correctness?
        self.app_version = Some(app_version.to_string());
        self
    }

    /// Set metrics state to pass into app builder on initialization.
    pub fn with_metrics_state(&mut self, metrics_state: MetricsState) -> &mut Self {
        self.metrics_state = Some(metrics_state);
        self
    }
}

/// Configuration of a single handler.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[non_exhaustive]
pub struct HandlerConfig {
    /// Method is completely disabled at runtime.
    #[serde(default)]
    pub disabled: bool,
    /// Method is hidden from OpenAPI specification.
    #[serde(default)]
    pub hidden: bool,
    /// CORS configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cors: Option<CorsConfig>,
    /// Rate limiter configuration.
    ///
    /// Either a single limit or a list of limits. Requests have to pass all of them, in order.
    /// Tokens taken by a limit are not returned if a later one rejects the request, so list
    /// narrower limits (like per-user) before wider ones (like global).
    #[serde(
        default,
        deserialize_with = "deserialize_rate_limits",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rate_limit: Vec<HandlerRateLimitConfig>,
    /// Throttling configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throttle: Option<u8>,
    /// Request timeout configuration.
    #[serde(default, skip_serializing_if = "HandlerTimeoutConfig::is_default")]
    pub timeout: HandlerTimeoutConfig,
    /// Required RBAC permissions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Toy provider: "decrypts" by reversing the payload.
    struct Reverse;

    impl SecretProvider for Reverse {
        fn scheme(&self) -> &str {
            "rev"
        }

        fn decrypt(
            &self,
            payload: &str,
        ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
            Ok(payload.chars().rev().collect())
        }
    }

    const YAML: &str = r#"
http_clients:
  logs:
    kind: plain
    headers:
      Authorization: "ENC[rev:terces]"
"#;

    fn builder() -> ServiceConfigBuilder<()> {
        ServiceConfig::builder().with_source(config::File::from_str(YAML, config::FileFormat::Yaml))
    }

    #[test]
    fn decrypts_values_while_building() {
        let cfg = builder().with_secret_provider(Reverse).build().unwrap();
        assert_eq!(
            cfg.app.http_clients["logs"].extra_headers["Authorization"],
            "secret"
        );
    }

    #[test]
    fn fails_without_matching_provider() {
        let err = builder().build().unwrap_err();
        assert!(matches!(err, ServiceConfigError::Secret(_)));
    }
}

//! Support for encrypted values in configuration.
//!
//! A configuration value of the form `ENC[scheme:payload]` is replaced with the output of the
//! [`SecretProvider`] registered for `scheme`. This works for any string value, regardless of
//! which source (file, environment variable, custom source) it came from.

use std::error::Error;

use config::{Value, ValueKind};

/// Boxed error returned by [`SecretProvider`] implementations.
type BoxError = Box<dyn Error + Send + Sync>;

/// Application-supplied decryptor for encrypted configuration values.
pub trait SecretProvider: Send + Sync {
    /// Name that selects this provider in `ENC[scheme:payload]`.
    fn scheme(&self) -> &str;

    /// Decrypt the `payload` part of an encrypted value.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the payload could not be decrypted. Configuration loading then fails.
    fn decrypt(&self, payload: &str) -> Result<String, BoxError>;
}

/// Error decrypting a configuration value.
#[derive(Debug, thiserror::Error)]
#[error("unable to decrypt configuration value `{path}`: {source}")]
pub struct SecretError {
    /// Dotted path of the value inside the configuration.
    path: String,
    /// Underlying error.
    source: BoxError,
}

/// Split `ENC[scheme:payload]` into scheme and payload.
fn parse_encrypted(value: &str) -> Option<(&str, &str)> {
    value
        .strip_prefix("ENC[")?
        .strip_suffix(']')?
        .split_once(':')
}

/// Decrypt every encrypted string found in the configuration tree, in place.
///
/// Encrypted values are never left as they are: an unknown scheme is an error, so that
/// ciphertext cannot be used by mistake in place of the real secret.
pub(crate) fn decrypt_tree(
    value: &mut Value,
    providers: &[Box<dyn SecretProvider>],
    path: &str,
) -> Result<(), SecretError> {
    match &mut value.kind {
        ValueKind::String(s) => {
            if let Some((scheme, payload)) = parse_encrypted(s) {
                let decrypted = providers
                    .iter()
                    .find(|p| p.scheme() == scheme)
                    .ok_or_else(|| BoxError::from(format!("no provider for scheme `{scheme}`")))
                    .and_then(|p| p.decrypt(payload))
                    .map_err(|source| SecretError {
                        path: path.to_string(),
                        source,
                    })?;
                *s = decrypted;
            }
        }
        ValueKind::Table(table) => {
            for (key, child) in table {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                decrypt_tree(child, providers, &child_path)?;
            }
        }
        ValueKind::Array(array) => {
            for (idx, child) in array.iter_mut().enumerate() {
                decrypt_tree(child, providers, &format!("{path}[{idx}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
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

        fn decrypt(&self, payload: &str) -> Result<String, BoxError> {
            if payload == "fail" {
                return Err("boom".into());
            }
            Ok(payload.chars().rev().collect())
        }
    }

    fn providers() -> Vec<Box<dyn SecretProvider>> {
        vec![Box::new(Reverse)]
    }

    fn string(s: &str) -> Value {
        Value::new(None, ValueKind::String(s.to_string()))
    }

    #[test]
    fn parses_only_well_formed_values() {
        assert_eq!(parse_encrypted("ENC[rev:abc]"), Some(("rev", "abc")));
        assert_eq!(parse_encrypted("ENC[rev:a:b]"), Some(("rev", "a:b")));
        assert_eq!(parse_encrypted("plain"), None);
        assert_eq!(parse_encrypted("ENC[rev:abc"), None);
        assert_eq!(parse_encrypted("ENC[nocolon]"), None);
    }

    #[test]
    fn decrypts_nested_values_and_leaves_others() {
        let mut value = Value::new(
            None,
            ValueKind::Table(
                [
                    ("plain".to_string(), string("visible")),
                    (
                        "list".to_string(),
                        Value::new(None, ValueKind::Array(vec![string("ENC[rev:cba]")])),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
        );
        decrypt_tree(&mut value, &providers(), "").unwrap();
        let ValueKind::Table(table) = value.kind else {
            panic!("not a table")
        };
        assert_eq!(table["plain"].kind, ValueKind::String("visible".into()));
        assert_eq!(table["list"].kind, ValueKind::Array(vec![string("abc")]));
    }

    #[test]
    fn unknown_scheme_is_an_error() {
        let mut value = string("ENC[nope:abc]");
        let err = decrypt_tree(&mut value, &providers(), "auth.key").unwrap_err();
        assert!(err.to_string().contains("auth.key"));
        assert!(err.to_string().contains("no provider for scheme `nope`"));
    }

    #[test]
    fn provider_error_is_reported_with_path() {
        let mut value = string("ENC[rev:fail]");
        let err = decrypt_tree(&mut value, &providers(), "a.b").unwrap_err();
        assert_eq!(
            err.to_string(),
            "unable to decrypt configuration value `a.b`: boom"
        );
    }
}

//! Global and collection configuration (`types/global.ts`).

use super::serde_util::{lenient_opt_map, lenient_opt_string, ser_opt_f64};
use super::{
    GlobalDiffConfig, GlobalSnapshotConfig, OutputConfig, ProfileConfig, RequestConfig, SslConfig,
    WatchConfig,
};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient_opt_map",
        skip_serializing_if = "Option::is_none"
    )]
    pub variables: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<RequestConfig>,
    #[serde(default)]
    pub requests: Vec<RequestConfig>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CiExitConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict_exit: Option<bool>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_u64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub fail_on: Option<u64>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_f64",
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_f64"
    )]
    pub fail_on_percentage: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionPoolConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_u64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_streams_per_host: Option<u64>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_u64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub keepalive_time: Option<u64>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_u64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub connect_timeout: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redact_secrets: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_protocols: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_paths: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<EnvConfig>,
    /// `sequential` | `parallel`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<String>,
    #[serde(
        deserialize_with = "crate::model::serde_util::opt_u64",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_concurrency: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_on_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http2: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_pool: Option<ConnectionPoolConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<CiExitConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssl: Option<SslConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<WatchConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<GlobalSnapshotConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<GlobalDiffConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<SecurityConfig>,
    #[serde(
        default,
        deserialize_with = "lenient_opt_map",
        skip_serializing_if = "Option::is_none"
    )]
    pub variables: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<RequestConfig>,
}

/// Live requests a parallel run allows when `maxConcurrency` is unset (or 0,
/// which `validate` reports as an error; there is no unlimited). One
/// connection per request past this point exhausts sockets and ports: 5k
/// unbounded requests mostly fail, 20k at 50 all pass in well under a second.
pub const DEFAULT_MAX_CONCURRENCY: u64 = 50;

impl GlobalConfig {
    /// Cap on live requests in a parallel run: a positive `maxConcurrency`,
    /// else [`DEFAULT_MAX_CONCURRENCY`].
    #[must_use]
    pub fn parallel_limit(&self) -> u64 {
        self.explicit_parallel_limit()
            .unwrap_or(DEFAULT_MAX_CONCURRENCY)
    }

    /// A positive `maxConcurrency` the user chose. Only such a limit stops
    /// launching after a failure; the default cap only spreads requests out.
    #[must_use]
    pub fn explicit_parallel_limit(&self) -> Option<u64> {
        self.max_concurrency.filter(|n| *n > 0)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YamlFile {
    #[serde(
        default,
        deserialize_with = "lenient_opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<GlobalConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<CollectionConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<Vec<RequestConfig>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestConfig>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(max_concurrency: Option<u64>) -> u64 {
        GlobalConfig {
            max_concurrency,
            ..Default::default()
        }
        .parallel_limit()
    }

    #[test]
    fn parallel_limit_defaults_to_50() {
        assert_eq!(limit(None), 50);
        assert_eq!(limit(Some(0)), 50, "0 is no opt-out");
    }

    #[test]
    fn parallel_limit_keeps_explicit_values() {
        assert_eq!(limit(Some(1)), 1);
        assert_eq!(limit(Some(500)), 500);
    }
}

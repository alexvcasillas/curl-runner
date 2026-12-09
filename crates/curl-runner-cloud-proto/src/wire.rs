use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::bundle::BundleFile;
use crate::error::ErrorCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Git,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Off,
    Public,
    Restricted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Member,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plan {
    Free,
    Team,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Input {
    pub name: String,
    pub description: Option<String>,
    pub secret: bool,
    pub required: bool,
    pub locked: bool,
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct GitMeta {
    pub commit: Option<String>,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    pub repo_url: Option<String>,
}

/// Sent gzipped (`Content-Encoding: gzip`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PublishRequest {
    pub files: Vec<BundleFile>,
    pub hash: String,
    pub inputs: Vec<Input>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub git: Option<GitMeta>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishStatus {
    Created,
    Unchanged,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct FileChanges {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PublishResponse {
    pub collection: String,
    pub version: u32,
    pub status: PublishStatus,
    pub changed: FileChanges,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct VersionSummary {
    pub number: u32,
    pub hash: String,
    pub published_at: DateTime<Utc>,
    pub publisher: String,
    pub git: Option<GitMeta>,
    pub file_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SharedInfo {
    pub team: String,
    /// The team's slug, which the studio deep link needs. Absent from older servers.
    #[serde(default)]
    pub team_slug: String,
    pub collection: String,
    pub name: String,
    pub description: Option<String>,
    pub version: u32,
    pub updated_at: DateTime<Utc>,
    pub request_count: u32,
    pub access: Access,
    /// The current version's inputs, so opening a link needs no snapshot.
    /// Absent from older servers and inside a [`Snapshot`] (it has its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<Input>>,
    /// The current version's top folders, in path order, at most
    /// [`MAX_FOLDERS`]. Absent like `inputs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<String>>,
}

/// The most top folders [`SharedInfo::folders`] lists.
pub const MAX_FOLDERS: usize = 20;

/// The top folders of `paths` in order of first use, at most [`MAX_FOLDERS`].
/// Files at the root have none.
pub fn top_folders<'p>(paths: impl IntoIterator<Item = &'p str>) -> Vec<String> {
    let mut tops: Vec<String> = Vec::new();
    for path in paths {
        if let Some((top, _)) = path.split_once('/')
            && !tops.iter().any(|t| t == top)
        {
            tops.push(top.to_string());
            if tops.len() == MAX_FOLDERS {
                break;
            }
        }
    }
    tops
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Snapshot {
    pub info: SharedInfo,
    pub files: Vec<BundleFile>,
    pub inputs: Vec<Input>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInMethod {
    Email,
    Github,
    Google,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignupMode {
    Open,
    Domains,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ServerInfo {
    pub version: String,
    pub sign_in: Vec<SignInMethod>,
    pub signup: SignupMode,
    pub billing: bool,
    /// The dashboard's public URL. Absent from servers that predate it.
    #[serde(default)]
    pub app_url: Option<String>,
    /// An announcement from the server's admins. Absent from servers that
    /// predate it, and `null` when none is showing to this caller.
    #[serde(default)]
    pub banner: Option<Banner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BannerTone {
    Info,
    Warning,
}

/// The announcement banner. `version` changes whenever an admin saves it, so
/// a client that hid it can show it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Banner {
    pub message: String,
    pub tone: BannerTone,
    pub link: Option<String>,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ErrorBody {
    pub error: ErrorCode,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_folders_in_order_of_first_use() {
        let paths = [
            "a.yaml",
            "rates/get.yaml",
            "labels/x.yaml",
            "rates/b/c.yaml",
            "z/y.yaml",
        ];
        assert_eq!(top_folders(paths), ["rates", "labels", "z"]);
        let many: Vec<String> = (0..30).map(|i| format!("f{i}/r.yaml")).collect();
        assert_eq!(
            top_folders(many.iter().map(String::as_str)).len(),
            MAX_FOLDERS
        );
    }

    #[test]
    fn shared_info_without_inputs_reads_and_writes_like_before() {
        let old = r#"{"team":"Acme","team_slug":"acme","collection":"c","name":"C","description":null,"version":1,"updated_at":"2026-11-01T10:00:00Z","request_count":2,"access":"public"}"#;
        let info: SharedInfo = serde_json::from_str(old).unwrap();
        assert_eq!((info.inputs.clone(), info.folders.clone()), (None, None));
        let back = serde_json::to_value(&info).unwrap();
        assert!(back.get("inputs").is_none() && back.get("folders").is_none());
    }

    #[test]
    fn server_info_banner_is_optional_on_the_wire() {
        let old = r#"{"version":"1","sign_in":["email"],"signup":"open","billing":false}"#;
        assert_eq!(
            serde_json::from_str::<ServerInfo>(old).unwrap().banner,
            None
        );
        let new = r#"{"version":"1","sign_in":[],"signup":"open","billing":false,
            "banner":{"message":"Hi","tone":"warning","link":null,"version":2}}"#;
        let banner = serde_json::from_str::<ServerInfo>(new)
            .unwrap()
            .banner
            .unwrap();
        assert_eq!(banner.tone, BannerTone::Warning);
        assert_eq!(banner.version, 2);
    }

    #[test]
    fn publish_request_roundtrip() {
        let req = PublishRequest {
            files: vec![BundleFile {
                path: "a.yaml".into(),
                text: "x".into(),
            }],
            hash: "h".into(),
            inputs: vec![],
            name: None,
            description: None,
            git: Some(GitMeta {
                commit: Some("abc".into()),
                git_ref: Some("main".into()),
                repo_url: None,
            }),
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(v["git"]["ref"], "main");
        assert!(v["git"].get("git_ref").is_none());
        let back: PublishRequest = serde_json::from_value(v).unwrap();
        assert_eq!(back, req);
    }
}

//! 发现功能：扫描仓库里的技能并解析元数据。

use super::*;
use std::ffi::OsStr;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskDiscoveryCacheEntry {
    #[serde(default)]
    scan_version: u32,
    host: String,
    owner: String,
    name: String,
    branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit_sha: Option<String>,
    resolved_branch: String,
    skills: Vec<DiscoverableSkill>,
}


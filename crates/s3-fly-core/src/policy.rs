//! AWS S3-Compatible Bucket Policy Engine & Multi-Tenant NAS ACL Templates.
//!
//! Provides:
//! 1. **Strict JSON parsing & validation** for AWS S3 bucket policy documents (`Version`,
//!    `Statement`, `Effect`, `Principal`/`NotPrincipal`, `Action`, `Resource`, `Condition`).
//! 2. **Standard IAM/S3 evaluation semantics**: any matching `Deny` overrides all `Allow`
//!    statements (`ExplicitDeny > ExplicitAllow > ImplicitDeny`), with non-backtracking
//!    wildcard matching (`*` and `?`) immune to ReDoS.
//! 3. **Ready-to-apply Multi-Tenant NAS Policy Templates** (`PolicyTemplate`) for family
//!    media shares, append-only anti-ransomware backups, public/LAN read-only prefixes,
//!    small-team prefix isolation, and owner-only lockouts — plus matching
//!    [`DeviceCapability`] recommendations for S3-Hive's P2P swarm layer.

use crate::error::{Result, S3FlyError};
use crate::security::DeviceCapability;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum serialized policy JSON size accepted by `PUT /{bucket}?policy` (64 KiB).
pub const MAX_BUCKET_POLICY_BYTES: usize = 64 * 1024;
/// Maximum number of statements per bucket policy document.
pub const MAX_POLICY_STATEMENTS: usize = 64;

fn default_policy_version() -> String {
    "2012-10-17".to_string()
}

/// AWS S3 bucket policy document (`GET`/`PUT /{bucket}?policy`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketPolicy {
    #[serde(rename = "Version", default = "default_policy_version")]
    pub version: String,
    #[serde(rename = "Id", skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "Statement", deserialize_with = "deserialize_statements")]
    pub statements: Vec<PolicyStatement>,
}

/// Single policy statement (`Allow` or `Deny`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyStatement {
    #[serde(rename = "Sid", skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    #[serde(rename = "Effect")]
    pub effect: PolicyEffect,
    #[serde(rename = "Principal", skip_serializing_if = "Option::is_none")]
    pub principal: Option<PrincipalSpec>,
    #[serde(rename = "NotPrincipal", skip_serializing_if = "Option::is_none")]
    pub not_principal: Option<PrincipalSpec>,
    #[serde(rename = "Action")]
    pub action: StringOrVec,
    #[serde(rename = "Resource")]
    pub resource: StringOrVec,
    #[serde(rename = "Condition", skip_serializing_if = "Option::is_none")]
    pub condition: Option<BTreeMap<String, BTreeMap<String, StringOrVec>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyEffect {
    Allow,
    Deny,
}

/// Accepts either a single string or a JSON array of strings (standard AWS IAM/S3 syntax).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    pub fn as_slice(&self) -> Vec<&str> {
        match self {
            Self::One(s) => vec![s.as_str()],
            Self::Many(v) => v.iter().map(String::as_str).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::One(s) => s.trim().is_empty(),
            Self::Many(v) => v.is_empty() || v.iter().all(|s| s.trim().is_empty()),
        }
    }
}

/// AWS S3 `Principal` / `NotPrincipal` representation.
///
/// Supports:
/// - `"*"` (anonymous + any authenticated caller)
/// - `{"AWS": "*"}` / `{"AWS": "alice"}` / `{"AWS": ["alice", "bob"]}`
/// - `["alice", "bob"]`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PrincipalSpec {
    WildcardOrSingle(String),
    List(Vec<String>),
    Map(BTreeMap<String, StringOrVec>),
}

impl PrincipalSpec {
    pub fn wildcard() -> Self {
        Self::WildcardOrSingle("*".to_string())
    }

    pub fn aws_single(principal: impl Into<String>) -> Self {
        let mut map = BTreeMap::new();
        map.insert("AWS".to_string(), StringOrVec::One(principal.into()));
        Self::Map(map)
    }

    pub fn aws_list(principals: Vec<String>) -> Self {
        if principals.is_empty() {
            return Self::wildcard();
        }
        let mut map = BTreeMap::new();
        if principals.len() == 1 {
            map.insert(
                "AWS".to_string(),
                StringOrVec::One(principals.into_iter().next().unwrap()),
            );
        } else {
            map.insert("AWS".to_string(), StringOrVec::Many(principals));
        }
        Self::Map(map)
    }

    fn entries(&self) -> Vec<&str> {
        match self {
            Self::WildcardOrSingle(s) => vec![s.as_str()],
            Self::List(v) => v.iter().map(String::as_str).collect(),
            Self::Map(m) => m.values().flat_map(StringOrVec::as_slice).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        let entries = self.entries();
        entries.is_empty() || entries.iter().all(|e| e.trim().is_empty())
    }

    /// Returns `true` if `caller` matches this principal spec.
    ///
    /// Anonymous callers (`caller == None`) match **only** explicit wildcards (`"*"`).
    /// Authenticated callers match `"*"`, exact identity strings, glob patterns, or the
    /// trailing IAM user/role name in `arn:aws:iam::<account>:user/<name>`.
    pub fn matches(&self, caller: Option<&str>) -> bool {
        for raw in self.entries() {
            let entry = raw.trim();
            if entry == "*" {
                return true;
            }
            let Some(principal) = caller else {
                continue;
            };
            if principal_entry_matches(entry, principal) {
                return true;
            }
        }
        false
    }
}

fn principal_entry_matches(entry: &str, caller: &str) -> bool {
    if wildcard_match(entry, caller, false) {
        return true;
    }
    // Allow matching bare access-key/username against standard AWS IAM user/role ARNs
    if let Some(short) = extract_iam_principal_name(entry) {
        if wildcard_match(short, caller, false) {
            return true;
        }
    }
    if let Some(caller_short) = extract_iam_principal_name(caller) {
        if wildcard_match(entry, caller_short, false) {
            return true;
        }
    }
    false
}

fn extract_iam_principal_name(arn: &str) -> Option<&str> {
    if !arn.starts_with("arn:aws:iam::") {
        return None;
    }
    let (_, tail) = arn.rsplit_once(':')?;
    if let Some(name) = tail.strip_prefix("user/") {
        Some(name)
    } else {
        tail.strip_prefix("role/")
    }
}

fn deserialize_statements<'de, D>(deserializer: D) -> std::result::Result<Vec<PolicyStatement>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(Box<PolicyStatement>),
        Many(Vec<PolicyStatement>),
    }
    match OneOrMany::deserialize(deserializer)? {
        OneOrMany::One(s) => Ok(vec![*s]),
        OneOrMany::Many(v) => Ok(v),
    }
}

/// Evaluation input for a single S3 request against a bucket's attached policy.
#[derive(Debug, Clone, Copy)]
pub struct PolicyEvalContext<'a> {
    /// Authenticated caller identity (access key, IAM ARN, or viewer ID); `None` = anonymous.
    pub principal: Option<&'a str>,
    /// Canonical S3 action name, e.g. `"s3:GetObject"`, `"s3:PutObject"`, `"s3:DeleteObject"`, `"s3:ListBucket"`.
    pub action: &'a str,
    /// Target bucket name.
    pub bucket: &'a str,
    /// Target object key (`None` for bucket-level actions like `s3:ListBucket`).
    pub key: Option<&'a str>,
    /// Optional `prefix` query parameter for `s3:ListBucket` `Condition` evaluation.
    pub prefix: Option<&'a str>,
}

/// Result of evaluating a [`BucketPolicy`] against a [`PolicyEvalContext`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyDecision {
    /// At least one matching `Effect: Deny` statement applied (always wins).
    ExplicitDeny,
    /// No `Deny` matched and at least one `Effect: Allow` statement matched.
    ExplicitAllow,
    /// No statement matched.
    ImplicitDeny,
}

impl BucketPolicy {
    /// Parse a raw JSON bucket policy and validate all structural and target-bucket invariants.
    pub fn parse_and_validate(raw_json: &str, expected_bucket: &str) -> Result<Self> {
        if raw_json.len() > MAX_BUCKET_POLICY_BYTES {
            return Err(S3FlyError::MalformedPolicy(format!(
                "bucket policy exceeds maximum size of {MAX_BUCKET_POLICY_BYTES} bytes"
            )));
        }
        let policy: Self = serde_json::from_str(raw_json)
            .map_err(|e| S3FlyError::MalformedPolicy(format!("invalid policy JSON: {e}")))?;
        policy.validate_for_bucket(expected_bucket)?;
        Ok(policy)
    }

    /// Validate policy syntax, versions, statements, principals, actions, and bucket ARNs.
    pub fn validate_for_bucket(&self, expected_bucket: &str) -> Result<()> {
        if self.version != "2012-10-17" && self.version != "2008-10-17" {
            return Err(S3FlyError::MalformedPolicy(format!(
                "unsupported policy Version '{}' (expected '2012-10-17')",
                self.version
            )));
        }
        if self.statements.is_empty() {
            return Err(S3FlyError::MalformedPolicy(
                "policy Statement list cannot be empty".into(),
            ));
        }
        if self.statements.len() > MAX_POLICY_STATEMENTS {
            return Err(S3FlyError::MalformedPolicy(format!(
                "policy has {} statements (max {MAX_POLICY_STATEMENTS})",
                self.statements.len()
            )));
        }

        let bucket_arn = format!("arn:aws:s3:::{expected_bucket}");
        let object_arn_prefix = format!("{bucket_arn}/");

        for (idx, stmt) in self.statements.iter().enumerate() {
            match (&stmt.principal, &stmt.not_principal) {
                (Some(p), None) => {
                    if p.is_empty() {
                        return Err(S3FlyError::MalformedPolicy(format!(
                            "statement #{idx} has empty Principal"
                        )));
                    }
                }
                (None, Some(np)) => {
                    if np.is_empty() {
                        return Err(S3FlyError::MalformedPolicy(format!(
                            "statement #{idx} has empty NotPrincipal"
                        )));
                    }
                }
                (Some(_), Some(_)) => {
                    return Err(S3FlyError::MalformedPolicy(format!(
                        "statement #{idx} cannot specify both Principal and NotPrincipal"
                    )));
                }
                (None, None) => {
                    return Err(S3FlyError::MalformedPolicy(format!(
                        "statement #{idx} must specify Principal or NotPrincipal"
                    )));
                }
            }

            if stmt.action.is_empty() {
                return Err(S3FlyError::MalformedPolicy(format!(
                    "statement #{idx} has empty Action"
                )));
            }
            for act in stmt.action.as_slice() {
                let a = act.trim();
                if a != "*" && !a.to_ascii_lowercase().starts_with("s3:") {
                    return Err(S3FlyError::MalformedPolicy(format!(
                        "statement #{idx} has invalid S3 Action '{a}'"
                    )));
                }
            }

            if stmt.resource.is_empty() {
                return Err(S3FlyError::MalformedPolicy(format!(
                    "statement #{idx} has empty Resource"
                )));
            }
            for res in stmt.resource.as_slice() {
                let r = res.trim();
                if r != bucket_arn && !r.starts_with(&object_arn_prefix) {
                    return Err(S3FlyError::MalformedPolicy(format!(
                        "statement #{idx} Resource '{r}' does not target bucket '{expected_bucket}'"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Evaluate the policy against `ctx` using AWS IAM/S3 precedence (`ExplicitDeny > ExplicitAllow > ImplicitDeny`).
    pub fn evaluate(&self, ctx: &PolicyEvalContext<'_>) -> PolicyDecision {
        let resource_arn = match ctx.key {
            Some(k) => format!("arn:aws:s3:::{}/{}", ctx.bucket, k.trim_start_matches('/')),
            None => format!("arn:aws:s3:::{}", ctx.bucket),
        };

        let mut any_allow = false;
        for stmt in &self.statements {
            if !statement_matches(stmt, ctx, &resource_arn) {
                continue;
            }
            match stmt.effect {
                PolicyEffect::Deny => return PolicyDecision::ExplicitDeny,
                PolicyEffect::Allow => any_allow = true,
            }
        }

        if any_allow {
            PolicyDecision::ExplicitAllow
        } else {
            PolicyDecision::ImplicitDeny
        }
    }

    pub fn to_pretty_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self)
            .map_err(|e| S3FlyError::Serialization(format!("failed to serialize bucket policy: {e}")))
    }
}

fn statement_matches(stmt: &PolicyStatement, ctx: &PolicyEvalContext<'_>, resource_arn: &str) -> bool {
    let principal_ok = match (&stmt.principal, &stmt.not_principal) {
        (Some(p), None) => p.matches(ctx.principal),
        (None, Some(np)) => !np.matches(ctx.principal),
        _ => false,
    };
    if !principal_ok {
        return false;
    }

    let action_ok = stmt
        .action
        .as_slice()
        .into_iter()
        .any(|pat| wildcard_match(pat.trim(), ctx.action, true));
    if !action_ok {
        return false;
    }

    let resource_ok = stmt
        .resource
        .as_slice()
        .into_iter()
        .any(|pat| wildcard_match(pat.trim(), resource_arn, false));
    if !resource_ok {
        return false;
    }

    if let Some(cond_map) = &stmt.condition {
        if !conditions_match(cond_map, ctx) {
            return false;
        }
    }

    true
}

fn conditions_match(
    cond_map: &BTreeMap<String, BTreeMap<String, StringOrVec>>,
    ctx: &PolicyEvalContext<'_>,
) -> bool {
    // All condition operators and keys are AND-combined; values within a key are OR-combined.
    for (op, key_map) in cond_map {
        for (cond_key, expected_vals) in key_map {
            let actual = resolve_condition_key(cond_key, ctx);
            let values = expected_vals.as_slice();
            let matched = match op.as_str() {
                "StringEquals" => actual.map(|a| values.contains(&a)).unwrap_or(false),
                "StringNotEquals" => actual.map(|a| !values.contains(&a)).unwrap_or(true),
                "StringLike" => actual
                    .map(|a| values.iter().any(|v| wildcard_match(v, a, false)))
                    .unwrap_or(false),
                "StringNotLike" => actual
                    .map(|a| values.iter().all(|v| !wildcard_match(v, a, false)))
                    .unwrap_or(true),
                // Unsupported operators fail closed rather than granting unexpected access.
                _ => false,
            };
            if !matched {
                return false;
            }
        }
    }
    true
}

fn resolve_condition_key<'a>(cond_key: &str, ctx: &PolicyEvalContext<'a>) -> Option<&'a str> {
    if cond_key.eq_ignore_ascii_case("s3:prefix") {
        ctx.prefix.or(Some(""))
    } else if cond_key.eq_ignore_ascii_case("aws:username") {
        ctx.principal
    } else {
        None
    }
}

/// Non-backtracking glob matcher supporting `*` (0+ chars) and `?` (single char).
/// Runs in O(pattern.len() * text.len()) worst-case time — immune to ReDoS.
pub fn wildcard_match(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    let p: Vec<char> = if case_insensitive {
        pattern.chars().map(|c| c.to_ascii_lowercase()).collect()
    } else {
        pattern.chars().collect()
    };
    let t: Vec<char> = if case_insensitive {
        text.chars().map(|c| c.to_ascii_lowercase()).collect()
    } else {
        text.chars().collect()
    };

    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

// =============================================================================
// MULTI-TENANT FAMILY & SMALL-TEAM NAS POLICY TEMPLATES
// =============================================================================

/// Curated multi-tenant bucket ACL policy templates for homelab, family, and small-team NAS setups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "template", rename_all = "snake_case")]
pub enum PolicyTemplate {
    /// Read-only LAN/public sharing (anonymous `s3:GetObject`, optional `s3:ListBucket`),
    /// optionally scoped to a sub-prefix such as `"public/"` or `"albums/2026/"`.
    PublicReadOnly {
        bucket: String,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        allow_list: bool,
    },
    /// Family shared NAS bucket: members can browse, view, and upload photos/files,
    /// while `s3:DeleteObject` and `s3:DeleteObjectVersion` are explicitly denied.
    FamilySharedNoDelete {
        bucket: String,
        #[serde(default)]
        members: Vec<String>,
    },
    /// Anti-ransomware append-only backup bucket for Restic, Kopia, or Duplicati:
    /// backup agents can write & read objects, but object/version/bucket deletes are denied.
    AppendOnlyBackup {
        bucket: String,
        #[serde(default)]
        writers: Vec<String>,
    },
    /// Small-team multi-tenant prefix isolation: confines a user or service principal
    /// strictly to `<prefix>/*` inside a shared bucket and denies access to sibling folders.
    TeamPrefixIsolated {
        bucket: String,
        principal: String,
        prefix: String,
        #[serde(default)]
        allow_delete: bool,
    },
    /// Strict owner-only lockout: explicitly denies every caller except `owner_principal`.
    PrivateOwnerOnly {
        bucket: String,
        owner_principal: String,
    },
}

/// Descriptive catalog entry returned by `/_fly/buckets/{bucket}/policy-templates`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolicyTemplateDescriptor {
    pub id: &'static str,
    pub title: &'static str,
    pub audience: &'static str,
    pub summary: &'static str,
    pub policy: BucketPolicy,
}

impl PolicyTemplate {
    /// Render this template into a validated AWS S3 [`BucketPolicy`].
    pub fn to_policy(&self) -> BucketPolicy {
        match self {
            Self::PublicReadOnly {
                bucket,
                prefix,
                allow_list,
            } => {
                let clean_prefix = prefix
                    .as_deref()
                    .map(|p| p.trim_matches('/').to_string())
                    .filter(|p| !p.is_empty());
                let obj_arn = match &clean_prefix {
                    Some(p) => format!("arn:aws:s3:::{bucket}/{p}/*"),
                    None => format!("arn:aws:s3:::{bucket}/*"),
                };
                let mut statements = vec![PolicyStatement {
                    sid: Some("PublicReadObjects".into()),
                    effect: PolicyEffect::Allow,
                    principal: Some(PrincipalSpec::wildcard()),
                    not_principal: None,
                    action: StringOrVec::One("s3:GetObject".into()),
                    resource: StringOrVec::One(obj_arn),
                    condition: None,
                }];
                if *allow_list {
                    let condition = clean_prefix.map(|p| {
                        let mut cond_vals = BTreeMap::new();
                        cond_vals.insert(
                            "s3:prefix".to_string(),
                            StringOrVec::Many(vec![p.clone(), format!("{p}/*")]),
                        );
                        let mut cond = BTreeMap::new();
                        cond.insert("StringLike".to_string(), cond_vals);
                        cond
                    });
                    statements.push(PolicyStatement {
                        sid: Some("PublicListBucket".into()),
                        effect: PolicyEffect::Allow,
                        principal: Some(PrincipalSpec::wildcard()),
                        not_principal: None,
                        action: StringOrVec::One("s3:ListBucket".into()),
                        resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}")),
                        condition,
                    });
                }
                BucketPolicy {
                    version: default_policy_version(),
                    id: Some(format!("s3-hive-public-readonly-{bucket}")),
                    statements,
                }
            }

            Self::FamilySharedNoDelete { bucket, members } => {
                let principal = PrincipalSpec::aws_list(members.clone());
                BucketPolicy {
                    version: default_policy_version(),
                    id: Some(format!("s3-hive-family-shared-nodelete-{bucket}")),
                    statements: vec![
                        PolicyStatement {
                            sid: Some("AllowFamilyReadWrite".into()),
                            effect: PolicyEffect::Allow,
                            principal: Some(principal.clone()),
                            not_principal: None,
                            action: StringOrVec::Many(vec![
                                "s3:GetObject".into(),
                                "s3:PutObject".into(),
                                "s3:ListBucket".into(),
                            ]),
                            resource: StringOrVec::Many(vec![
                                format!("arn:aws:s3:::{bucket}"),
                                format!("arn:aws:s3:::{bucket}/*"),
                            ]),
                            condition: None,
                        },
                        PolicyStatement {
                            sid: Some("DenyAllObjectDeletes".into()),
                            effect: PolicyEffect::Deny,
                            principal: Some(PrincipalSpec::wildcard()),
                            not_principal: None,
                            action: StringOrVec::Many(vec![
                                "s3:DeleteObject".into(),
                                "s3:DeleteObjectVersion".into(),
                            ]),
                            resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}/*")),
                            condition: None,
                        },
                    ],
                }
            }

            Self::AppendOnlyBackup { bucket, writers } => {
                let principal = PrincipalSpec::aws_list(writers.clone());
                BucketPolicy {
                    version: default_policy_version(),
                    id: Some(format!("s3-hive-append-only-backup-{bucket}")),
                    statements: vec![
                        PolicyStatement {
                            sid: Some("AllowBackupReadsAndWrites".into()),
                            effect: PolicyEffect::Allow,
                            principal: Some(principal),
                            not_principal: None,
                            action: StringOrVec::Many(vec![
                                "s3:GetObject".into(),
                                "s3:PutObject".into(),
                                "s3:ListBucket".into(),
                                "s3:AbortMultipartUpload".into(),
                                "s3:ListMultipartUploadParts".into(),
                            ]),
                            resource: StringOrVec::Many(vec![
                                format!("arn:aws:s3:::{bucket}"),
                                format!("arn:aws:s3:::{bucket}/*"),
                            ]),
                            condition: None,
                        },
                        PolicyStatement {
                            sid: Some("DenyDestructiveBackupMutations".into()),
                            effect: PolicyEffect::Deny,
                            principal: Some(PrincipalSpec::wildcard()),
                            not_principal: None,
                            action: StringOrVec::Many(vec![
                                "s3:DeleteObject".into(),
                                "s3:DeleteObjectVersion".into(),
                                "s3:DeleteBucket".into(),
                            ]),
                            resource: StringOrVec::Many(vec![
                                format!("arn:aws:s3:::{bucket}"),
                                format!("arn:aws:s3:::{bucket}/*"),
                            ]),
                            condition: None,
                        },
                    ],
                }
            }

            Self::TeamPrefixIsolated {
                bucket,
                principal,
                prefix,
                allow_delete,
            } => {
                let clean = prefix.trim_matches('/');
                let mut obj_actions = vec!["s3:GetObject".to_string(), "s3:PutObject".to_string()];
                if *allow_delete {
                    obj_actions.push("s3:DeleteObject".to_string());
                }

                let mut list_cond_vals = BTreeMap::new();
                list_cond_vals.insert(
                    "s3:prefix".to_string(),
                    StringOrVec::Many(vec![clean.to_string(), format!("{clean}/*")]),
                );
                let mut list_cond = BTreeMap::new();
                list_cond.insert("StringLike".to_string(), list_cond_vals);

                let mut deny_list_cond_vals = BTreeMap::new();
                deny_list_cond_vals.insert(
                    "s3:prefix".to_string(),
                    StringOrVec::Many(vec![clean.to_string(), format!("{clean}/*")]),
                );
                let mut deny_list_cond = BTreeMap::new();
                deny_list_cond.insert("StringNotLike".to_string(), deny_list_cond_vals);

                let mut statements = vec![
                    PolicyStatement {
                        sid: Some("AllowTeamPrefixList".into()),
                        effect: PolicyEffect::Allow,
                        principal: Some(PrincipalSpec::aws_single(principal.clone())),
                        not_principal: None,
                        action: StringOrVec::One("s3:ListBucket".into()),
                        resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}")),
                        condition: Some(list_cond),
                    },
                    PolicyStatement {
                        sid: Some("AllowTeamPrefixObjects".into()),
                        effect: PolicyEffect::Allow,
                        principal: Some(PrincipalSpec::aws_single(principal.clone())),
                        not_principal: None,
                        action: StringOrVec::Many(obj_actions),
                        resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}/{clean}/*")),
                        condition: None,
                    },
                    PolicyStatement {
                        sid: Some("DenyOtherPrefixListing".into()),
                        effect: PolicyEffect::Deny,
                        principal: Some(PrincipalSpec::aws_single(principal.clone())),
                        not_principal: None,
                        action: StringOrVec::One("s3:ListBucket".into()),
                        resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}")),
                        condition: Some(deny_list_cond),
                    },
                ];

                if !*allow_delete {
                    statements.push(PolicyStatement {
                        sid: Some("DenyTeamPrefixDeletes".into()),
                        effect: PolicyEffect::Deny,
                        principal: Some(PrincipalSpec::aws_single(principal.clone())),
                        not_principal: None,
                        action: StringOrVec::Many(vec![
                            "s3:DeleteObject".into(),
                            "s3:DeleteObjectVersion".into(),
                        ]),
                        resource: StringOrVec::One(format!("arn:aws:s3:::{bucket}/*")),
                        condition: None,
                    });
                }

                BucketPolicy {
                    version: default_policy_version(),
                    id: Some(format!("s3-hive-team-prefix-{bucket}-{clean}")),
                    statements,
                }
            }

            Self::PrivateOwnerOnly {
                bucket,
                owner_principal,
            } => BucketPolicy {
                version: default_policy_version(),
                id: Some(format!("s3-hive-private-owner-{bucket}")),
                statements: vec![PolicyStatement {
                    sid: Some("DenyEveryoneExceptOwner".into()),
                    effect: PolicyEffect::Deny,
                    principal: None,
                    not_principal: Some(PrincipalSpec::aws_single(owner_principal.clone())),
                    action: StringOrVec::One("s3:*".into()),
                    resource: StringOrVec::Many(vec![
                        format!("arn:aws:s3:::{bucket}"),
                        format!("arn:aws:s3:::{bucket}/*"),
                    ]),
                    condition: None,
                }],
            },
        }
    }

    pub fn to_pretty_json(&self) -> Result<String> {
        self.to_policy().to_pretty_json()
    }

    /// Derive a matching swarm-layer [`DeviceCapability`] for peers participating in this bucket.
    pub fn recommended_capability(&self, device_id: impl Into<String>) -> DeviceCapability {
        match self {
            Self::PublicReadOnly { bucket, .. } => DeviceCapability {
                device_id: device_id.into(),
                allowed_buckets: vec![bucket.clone()],
                can_read: true,
                can_write: false,
                can_delete: false,
                can_rotate_keys: false,
                can_admin_membership: false,
                revoked: false,
                expires_at: None,
            },
            Self::FamilySharedNoDelete { bucket, .. } | Self::AppendOnlyBackup { bucket, .. } => {
                DeviceCapability::scoped_member(device_id, vec![bucket.clone()], false)
            }
            Self::TeamPrefixIsolated {
                bucket,
                allow_delete,
                ..
            } => DeviceCapability::scoped_member(device_id, vec![bucket.clone()], *allow_delete),
            Self::PrivateOwnerOnly { bucket, .. } => {
                let mut cap = DeviceCapability::full_anchor(device_id);
                cap.allowed_buckets = vec![bucket.clone()];
                cap
            }
        }
    }

    /// Return all 5 curated multi-tenant NAS templates instantiated for `bucket`.
    pub fn catalog_for_bucket(bucket: &str) -> Vec<PolicyTemplateDescriptor> {
        vec![
            PolicyTemplateDescriptor {
                id: "family-shared-no-delete",
                title: "Family Shared NAS (No-Delete Guard)",
                audience: "Family NAS / Shared Media",
                summary: "Allows reading and uploading shared photos & files while explicitly denying object/version deletion.",
                policy: Self::FamilySharedNoDelete {
                    bucket: bucket.to_string(),
                    members: vec![],
                }
                .to_policy(),
            },
            PolicyTemplateDescriptor {
                id: "append-only-backup",
                title: "Append-Only Anti-Ransomware Backup",
                audience: "Restic / Kopia / Duplicati",
                summary: "Permits backup reads, uploads, and multipart completion while denying all object, version, and bucket deletes.",
                policy: Self::AppendOnlyBackup {
                    bucket: bucket.to_string(),
                    writers: vec![],
                }
                .to_policy(),
            },
            PolicyTemplateDescriptor {
                id: "public-read-prefix",
                title: "Read-Only LAN / Public Share Prefix",
                audience: "Static Assets / Shared Albums",
                summary: "Grants anonymous read-only s3:GetObject and scoped s3:ListBucket strictly under the public/ prefix.",
                policy: Self::PublicReadOnly {
                    bucket: bucket.to_string(),
                    prefix: Some("public".to_string()),
                    allow_list: true,
                }
                .to_policy(),
            },
            PolicyTemplateDescriptor {
                id: "team-prefix-isolated",
                title: "Small-Team Prefix Isolation",
                audience: "Small Teams / Multi-Tenant Services",
                summary: "Restricts a named principal to listing and writing strictly inside their own team-a/ prefix without delete rights.",
                policy: Self::TeamPrefixIsolated {
                    bucket: bucket.to_string(),
                    principal: "team-a-member".to_string(),
                    prefix: "team-a".to_string(),
                    allow_delete: false,
                }
                .to_policy(),
            },
            PolicyTemplateDescriptor {
                id: "private-owner-only",
                title: "Private Owner-Only Lockout",
                audience: "Sensitive Records / Admin Vault",
                summary: "Uses NotPrincipal to deny every S3 operation to all principals except the designated bucket owner.",
                policy: Self::PrivateOwnerOnly {
                    bucket: bucket.to_string(),
                    owner_principal: "s3flyadmin".to_string(),
                }
                .to_policy(),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::CapabilityAction;
    use chrono::Utc;

    #[test]
    fn public_read_prefix_template_allows_anonymous_reads_only_under_prefix() {
        let tpl = PolicyTemplate::PublicReadOnly {
            bucket: "photos".into(),
            prefix: Some("public".into()),
            allow_list: true,
        };
        let json = tpl.to_pretty_json().unwrap();
        let parsed = BucketPolicy::parse_and_validate(&json, "photos").unwrap();

        // Anonymous GET inside public/ -> ExplicitAllow
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:GetObject",
                bucket: "photos",
                key: Some("public/beach.jpg"),
                prefix: None,
            }),
            PolicyDecision::ExplicitAllow
        );

        // Anonymous GET outside public/ -> ImplicitDeny
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:GetObject",
                bucket: "photos",
                key: Some("private/tax.pdf"),
                prefix: None,
            }),
            PolicyDecision::ImplicitDeny
        );

        // Anonymous PUT inside public/ -> ImplicitDeny
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:PutObject",
                bucket: "photos",
                key: Some("public/evil.exe"),
                prefix: None,
            }),
            PolicyDecision::ImplicitDeny
        );

        // Anonymous ListBucket with prefix=public/ -> ExplicitAllow; root prefix="" -> ImplicitDeny
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:ListBucket",
                bucket: "photos",
                key: None,
                prefix: Some("public/2026/"),
            }),
            PolicyDecision::ExplicitAllow
        );
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:ListBucket",
                bucket: "photos",
                key: None,
                prefix: Some("private/"),
            }),
            PolicyDecision::ImplicitDeny
        );

        let cap = tpl.recommended_capability("living-room-tv");
        assert!(cap.allows(CapabilityAction::Read, Some("photos"), Utc::now()));
        assert!(!cap.allows(CapabilityAction::Write, Some("photos"), Utc::now()));
        assert!(!cap.allows(CapabilityAction::Delete, Some("photos"), Utc::now()));
    }

    #[test]
    fn append_only_backup_denies_deletes_even_when_allow_matches() {
        let tpl = PolicyTemplate::AppendOnlyBackup {
            bucket: "restic-vault".into(),
            writers: vec!["restic-bot".into()],
        };
        let json = tpl.to_pretty_json().unwrap();
        let parsed = BucketPolicy::parse_and_validate(&json, "restic-vault").unwrap();

        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: Some("restic-bot"),
                action: "s3:PutObject",
                bucket: "restic-vault",
                key: Some("data/ab/abcd"),
                prefix: None,
            }),
            PolicyDecision::ExplicitAllow
        );
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: Some("restic-bot"),
                action: "s3:DeleteObject",
                bucket: "restic-vault",
                key: Some("data/ab/abcd"),
                prefix: None,
            }),
            PolicyDecision::ExplicitDeny
        );
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: Some("s3flyadmin"),
                action: "s3:DeleteObjectVersion",
                bucket: "restic-vault",
                key: Some("snapshots/001"),
                prefix: None,
            }),
            PolicyDecision::ExplicitDeny
        );

        let cap = tpl.recommended_capability("nas-backup-client");
        assert!(cap.allows(CapabilityAction::Write, Some("restic-vault"), Utc::now()));
        assert!(!cap.allows(CapabilityAction::Delete, Some("restic-vault"), Utc::now()));
    }

    #[test]
    fn team_prefix_isolation_and_owner_lockout_enforce_boundaries() {
        let team = PolicyTemplate::TeamPrefixIsolated {
            bucket: "studio".into(),
            principal: "alice".into(),
            prefix: "design".into(),
            allow_delete: false,
        };
        let team_policy =
            BucketPolicy::parse_and_validate(&team.to_pretty_json().unwrap(), "studio").unwrap();

        assert_eq!(
            team_policy.evaluate(&PolicyEvalContext {
                principal: Some("arn:aws:iam::123456789012:user/alice"),
                action: "s3:PutObject",
                bucket: "studio",
                key: Some("design/mockup.fig"),
                prefix: None,
            }),
            PolicyDecision::ExplicitAllow
        );
        assert_eq!(
            team_policy.evaluate(&PolicyEvalContext {
                principal: Some("alice"),
                action: "s3:ListBucket",
                bucket: "studio",
                key: None,
                prefix: Some("finance/"),
            }),
            PolicyDecision::ExplicitDeny
        );
        assert_eq!(
            team_policy.evaluate(&PolicyEvalContext {
                principal: Some("alice"),
                action: "s3:DeleteObject",
                bucket: "studio",
                key: Some("design/mockup.fig"),
                prefix: None,
            }),
            PolicyDecision::ExplicitDeny
        );

        let private = PolicyTemplate::PrivateOwnerOnly {
            bucket: "taxes".into(),
            owner_principal: "owner-key".into(),
        };
        let priv_policy =
            BucketPolicy::parse_and_validate(&private.to_pretty_json().unwrap(), "taxes").unwrap();

        // Owner is NOT denied by NotPrincipal
        assert_eq!(
            priv_policy.evaluate(&PolicyEvalContext {
                principal: Some("owner-key"),
                action: "s3:GetObject",
                bucket: "taxes",
                key: Some("2026.pdf"),
                prefix: None,
            }),
            PolicyDecision::ImplicitDeny
        );
        // Any other principal or anonymous caller gets ExplicitDeny
        assert_eq!(
            priv_policy.evaluate(&PolicyEvalContext {
                principal: Some("guest"),
                action: "s3:GetObject",
                bucket: "taxes",
                key: Some("2026.pdf"),
                prefix: None,
            }),
            PolicyDecision::ExplicitDeny
        );
        assert_eq!(
            priv_policy.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:ListBucket",
                bucket: "taxes",
                key: None,
                prefix: None,
            }),
            PolicyDecision::ExplicitDeny
        );
    }

    #[test]
    fn validation_rejects_malformed_and_cross_bucket_policies() {
        // Invalid JSON
        assert!(matches!(
            BucketPolicy::parse_and_validate("{not-json", "demo"),
            Err(S3FlyError::MalformedPolicy(_))
        ));

        // Cross-bucket ARN injection
        let cross_bucket = r#"{
            "Version": "2012-10-17",
            "Statement": [{
                "Effect": "Allow",
                "Principal": "*",
                "Action": "s3:GetObject",
                "Resource": "arn:aws:s3:::other-bucket/*"
            }]
        }"#;
        assert!(matches!(
            BucketPolicy::parse_and_validate(cross_bucket, "demo"),
            Err(S3FlyError::MalformedPolicy(_))
        ));

        // Single-object Statement (non-array) is valid AWS S3 syntax
        let single_stmt = r#"{
            "Version": "2012-10-17",
            "Statement": {
                "Effect": "Allow",
                "Principal": {"AWS": "*"},
                "Action": "s3:getobject",
                "Resource": "arn:aws:s3:::demo/*"
            }
        }"#;
        let parsed = BucketPolicy::parse_and_validate(single_stmt, "demo").unwrap();
        assert_eq!(parsed.statements.len(), 1);
        assert_eq!(
            parsed.evaluate(&PolicyEvalContext {
                principal: None,
                action: "s3:GetObject",
                bucket: "demo",
                key: Some("readme.txt"),
                prefix: None,
            }),
            PolicyDecision::ExplicitAllow
        );

        // Catalog produces 5 valid templates for any bucket
        let catalog = PolicyTemplate::catalog_for_bucket("family-nas");
        assert_eq!(catalog.len(), 5);
        for desc in catalog {
            desc.policy.validate_for_bucket("family-nas").unwrap();
        }
    }

    #[test]
    fn wildcard_matcher_handles_globs_and_non_backtracking_inputs() {
        assert!(wildcard_match("s3:Get*", "s3:GetObject", true));
        assert!(wildcard_match("arn:aws:s3:::bkt/a?c/*", "arn:aws:s3:::bkt/abc/file.txt", false));
        assert!(!wildcard_match("arn:aws:s3:::bkt/a?c/*", "arn:aws:s3:::bkt/abdc/file.txt", false));
        // Classic ReDoS stress pattern finishes instantaneously
        let evil_pat = "*a*a*a*a*a*a*a*a*a*a*a*a*b";
        let evil_txt = "a".repeat(200);
        assert!(!wildcard_match(evil_pat, &evil_txt, false));
    }
}

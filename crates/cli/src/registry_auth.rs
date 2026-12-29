//! Multi-tenant registry authentication, salted SHA-256 scoped API tokens,
//! `@org` scope enforcement, and per-package ownership + server-pinned Ed25519 signers.
//!
//! All metadata is persisted crash-safely under `_meta/{users,tokens,owners}.json`
//! (owner-only `0600` permissions on Unix, atomic rename or S3 ETag CAS).

use crate::lsp::{JsonParser, JsonValue};
use crate::package::{hash_bytes_sha256, package_scope};
use crate::trust::validate_ed25519_pub_hex;
use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

pub const USERS_META_KEY: &str = "_meta/users.json";
pub const TOKENS_META_KEY: &str = "_meta/tokens.json";
pub const OWNERS_META_KEY: &str = "_meta/owners.json";
pub const REVOKED_META_KEY: &str = "_meta/revoked_signers.json";

#[derive(Debug, Clone)]
pub struct RegistryUser {
    pub username: String,
    pub role: String, // "user" | "admin"
    pub orgs: Vec<String>,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct StoredApiToken {
    pub id: String,
    pub username: String,
    pub name: String,
    pub salt_hex: String,
    pub token_hash: String,
    pub scopes: Vec<String>,           // "publish", "yank", "owner", "admin"
    pub allowed_packages: Vec<String>, // empty = all permitted packages
    pub created_at_ms: u64,
    pub expires_at_ms: Option<u64>,
    pub revoked: bool,
}

#[derive(Debug, Clone)]
pub struct PackageOwnership {
    pub name: String,
    pub owners: Vec<String>,
    pub allowed_signers: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AuthPrincipal {
    pub username: String,
    pub role: String,
    pub orgs: Vec<String>,
    pub scopes: Vec<String>,
    pub allowed_packages: Vec<String>,
    pub token_id: String,
}

impl AuthPrincipal {
    pub fn legacy_admin() -> Self {
        Self {
            username: "__admin__".to_string(),
            role: "admin".to_string(),
            orgs: Vec::new(),
            scopes: vec![
                "publish".to_string(),
                "yank".to_string(),
                "owner".to_string(),
                "admin".to_string(),
            ],
            allowed_packages: Vec::new(),
            token_id: "legacy_admin".to_string(),
        }
    }

    pub fn is_admin(&self) -> bool {
        self.role == "admin" && self.scopes.iter().any(|s| s == "admin")
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope || s == "admin")
    }

    pub fn permits_package(&self, pkg_name: &str) -> bool {
        self.allowed_packages.is_empty() || self.allowed_packages.iter().any(|p| p == pkg_name)
    }

    pub fn is_org_member(&self, org_scope: &str) -> bool {
        self.role == "admin" || self.orgs.iter().any(|o| o.eq_ignore_ascii_case(org_scope))
    }
}

#[derive(Debug, Clone, Default)]
pub struct RegistryAuthStore {
    pub users: BTreeMap<String, RegistryUser>,
    pub tokens: Vec<StoredApiToken>,
    pub owners: BTreeMap<String, PackageOwnership>,
    pub revoked_signers: Vec<String>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn validate_username(username: &str) -> Result<(), String> {
    if username.is_empty()
        || username.len() > 48
        || username.starts_with('-')
        || !username
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(format!("Invalid registry username '{username}'"));
    }
    Ok(())
}

fn hash_salted_token(salt_hex: &str, raw_token: &str) -> String {
    hash_bytes_sha256(format!("{salt_hex}:{raw_token}").as_bytes())
}

fn generate_random_hex(byte_len: usize) -> Result<String, String> {
    let bytes = syntra_runtime::value::secure_random_bytes(byte_len)?;
    Ok(crate::package::to_hex(&bytes))
}

impl RegistryAuthStore {
    pub fn add_or_update_user(
        &mut self,
        username: &str,
        role: &str,
        orgs: Vec<String>,
    ) -> Result<RegistryUser, String> {
        validate_username(username)?;
        let role_norm = match role {
            "user" | "admin" => role.to_string(),
            other => {
                return Err(format!(
                    "Invalid role '{other}': expected 'user' or 'admin'"
                ));
            }
        };
        let mut clean_orgs = Vec::new();
        for o in orgs {
            let trimmed = o.trim();
            if trimmed.is_empty() {
                continue;
            }
            let with_at = if trimmed.starts_with('@') {
                trimmed.to_lowercase()
            } else {
                format!("@{}", trimmed.to_lowercase())
            };
            if with_at.contains('/') || with_at.len() < 2 {
                return Err(format!("Invalid organization scope '{trimmed}'"));
            }
            if !clean_orgs.contains(&with_at) {
                clean_orgs.push(with_at);
            }
        }
        clean_orgs.sort();

        let user = RegistryUser {
            username: username.to_string(),
            role: role_norm,
            orgs: clean_orgs,
            created_at_ms: self
                .users
                .get(username)
                .map(|u| u.created_at_ms)
                .unwrap_or_else(now_epoch_ms),
        };
        self.users.insert(username.to_string(), user.clone());
        Ok(user)
    }

    /// Creates a new scoped API token `syn_tok_<64_hex>` for an existing user.
    /// Stores ONLY the salted SHA-256 hash; returns `(token_record, plaintext_secret_once)`.
    pub fn create_token(
        &mut self,
        username: &str,
        token_name: &str,
        scopes: Vec<String>,
        allowed_packages: Vec<String>,
        ttl_days: Option<u64>,
    ) -> Result<(StoredApiToken, String), String> {
        let user = self
            .users
            .get(username)
            .ok_or_else(|| format!("Unknown user '{username}'"))?;
        let mut clean_scopes = Vec::new();
        for s in scopes {
            let st = s.trim().to_lowercase();
            match st.as_str() {
                "publish" | "yank" | "owner" => {
                    if !clean_scopes.contains(&st) {
                        clean_scopes.push(st);
                    }
                }
                "admin" => {
                    if user.role != "admin" {
                        return Err(format!(
                            "User '{username}' does not have admin role and cannot mint an 'admin' token"
                        ));
                    }
                    if !clean_scopes.contains(&st) {
                        clean_scopes.push(st);
                    }
                }
                other => {
                    return Err(format!(
                        "Invalid token scope '{other}': expected publish, yank, owner, or admin"
                    ));
                }
            }
        }
        if clean_scopes.is_empty() {
            clean_scopes.push("publish".to_string());
        }

        let secret_hex = generate_random_hex(32)?;
        let raw_token = format!("syn_tok_{secret_hex}");
        let salt_hex = generate_random_hex(16)?;
        let token_hash = hash_salted_token(&salt_hex, &raw_token);
        let id = format!("tok_{}", &generate_random_hex(8)?);
        let now = now_epoch_ms();
        let expires_at_ms =
            ttl_days.map(|days| now.saturating_add(days.saturating_mul(24 * 60 * 60 * 1000)));

        let rec = StoredApiToken {
            id,
            username: username.to_string(),
            name: if token_name.trim().is_empty() {
                "default".to_string()
            } else {
                token_name.trim().to_string()
            },
            salt_hex,
            token_hash,
            scopes: clean_scopes,
            allowed_packages,
            created_at_ms: now,
            expires_at_ms,
            revoked: false,
        };
        self.tokens.push(rec.clone());
        Ok((rec, raw_token))
    }

    pub fn revoke_token(&mut self, token_id: &str, actor: &AuthPrincipal) -> Result<(), String> {
        let tok = self
            .tokens
            .iter_mut()
            .find(|t| t.id == token_id)
            .ok_or_else(|| format!("Token '{token_id}' not found"))?;
        if !actor.is_admin() && tok.username != actor.username {
            return Err("Forbidden: cannot revoke another user's token".to_string());
        }
        tok.revoked = true;
        Ok(())
    }

    pub fn authenticate_bearer(
        &self,
        bearer: &str,
        legacy_admin_token: Option<&str>,
    ) -> Option<AuthPrincipal> {
        if let Some(legacy) = legacy_admin_token {
            if constant_time_eq(bearer.as_bytes(), legacy.as_bytes()) {
                return Some(AuthPrincipal::legacy_admin());
            }
        }
        let now = now_epoch_ms();
        for tok in &self.tokens {
            if tok.revoked {
                continue;
            }
            if tok.expires_at_ms.is_some_and(|exp| now > exp) {
                continue;
            }
            let candidate = hash_salted_token(&tok.salt_hex, bearer);
            if constant_time_eq(candidate.as_bytes(), tok.token_hash.as_bytes()) {
                let user = self.users.get(&tok.username)?;
                return Some(AuthPrincipal {
                    username: user.username.clone(),
                    role: user.role.clone(),
                    orgs: user.orgs.clone(),
                    scopes: tok.scopes.clone(),
                    allowed_packages: tok.allowed_packages.clone(),
                    token_id: tok.id.clone(),
                });
            }
        }
        None
    }

    /// Enforces package publish authorization, `@org` scope ACL, and server-side Ed25519 signer pinning.
    /// Claims first-publisher ownership when publishing a brand new package.
    pub fn authorize_and_claim_publish(
        &mut self,
        actor: &AuthPrincipal,
        pkg_name: &str,
        signer_pub_hex: &str,
    ) -> Result<(), (u16, String)> {
        if !actor.has_scope("publish") {
            return Err((
                403,
                "Forbidden: API token lacks 'publish' scope".to_string(),
            ));
        }
        if !actor.permits_package(pkg_name) {
            return Err((
                403,
                format!("Forbidden: API token is not permitted to publish '{pkg_name}'"),
            ));
        }
        let signer_norm =
            validate_ed25519_pub_hex(signer_pub_hex, "signer_public_key").map_err(|e| (400, e))?;
        if self
            .revoked_signers
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&signer_norm))
        {
            return Err((
                403,
                format!("Forbidden: signing key '{signer_norm}' has been revoked"),
            ));
        }

        if let Some(existing) = self.owners.get(pkg_name) {
            let is_owner = actor.is_admin() || existing.owners.iter().any(|o| o == &actor.username);
            if !is_owner {
                return Err((
                    403,
                    format!(
                        "Forbidden: user '{}' is not an owner of package '{pkg_name}'",
                        actor.username
                    ),
                ));
            }
            if !existing.allowed_signers.is_empty()
                && !existing
                    .allowed_signers
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(&signer_norm))
            {
                return Err((
                    403,
                    format!(
                        "Forbidden: Ed25519 signer '{signer_norm}' is not in server-pinned allowed_signers for '{pkg_name}'"
                    ),
                ));
            }
            return Ok(());
        }

        // First-time publish: enforce `@org` scope membership before claiming
        if let Some(org_scope) = package_scope(pkg_name) {
            if !actor.is_org_member(org_scope) {
                return Err((
                    403,
                    format!(
                        "Forbidden: user '{}' is not a member of organization scope '{org_scope}'",
                        actor.username
                    ),
                ));
            }
        }
        let initial_owners = if actor.username == "__admin__" {
            Vec::new()
        } else {
            vec![actor.username.clone()]
        };
        self.owners.insert(
            pkg_name.to_string(),
            PackageOwnership {
                name: pkg_name.to_string(),
                owners: initial_owners,
                allowed_signers: vec![signer_norm],
            },
        );
        Ok(())
    }

    pub fn authorize_yank(
        &self,
        actor: &AuthPrincipal,
        pkg_name: &str,
    ) -> Result<(), (u16, String)> {
        if !actor.has_scope("yank") {
            return Err((403, "Forbidden: API token lacks 'yank' scope".to_string()));
        }
        if !actor.permits_package(pkg_name) {
            return Err((
                403,
                format!("Forbidden: API token is not permitted to yank '{pkg_name}'"),
            ));
        }
        if actor.is_admin() {
            return Ok(());
        }
        if let Some(existing) = self.owners.get(pkg_name) {
            if existing.owners.iter().any(|o| o == &actor.username) {
                return Ok(());
            }
        }
        Err((
            403,
            format!(
                "Forbidden: user '{}' is not an owner of package '{pkg_name}'",
                actor.username
            ),
        ))
    }

    pub fn authorize_owner_mutation(
        &self,
        actor: &AuthPrincipal,
        pkg_name: &str,
    ) -> Result<(), (u16, String)> {
        if !actor.has_scope("owner") {
            return Err((403, "Forbidden: API token lacks 'owner' scope".to_string()));
        }
        if !actor.permits_package(pkg_name) {
            return Err((
                403,
                format!("Forbidden: API token is not permitted to manage owners of '{pkg_name}'"),
            ));
        }
        if actor.is_admin() {
            return Ok(());
        }
        if let Some(existing) = self.owners.get(pkg_name) {
            if existing.owners.iter().any(|o| o == &actor.username) {
                return Ok(());
            }
        }
        Err((
            403,
            format!(
                "Forbidden: user '{}' is not an owner of package '{pkg_name}'",
                actor.username
            ),
        ))
    }

    pub fn add_owner(&mut self, pkg_name: &str, username: &str) -> Result<(), String> {
        if !self.users.contains_key(username) {
            return Err(format!("User '{username}' does not exist"));
        }
        let rec = self
            .owners
            .entry(pkg_name.to_string())
            .or_insert_with(|| PackageOwnership {
                name: pkg_name.to_string(),
                owners: Vec::new(),
                allowed_signers: Vec::new(),
            });
        if !rec.owners.iter().any(|o| o == username) {
            rec.owners.push(username.to_string());
            rec.owners.sort();
        }
        Ok(())
    }

    pub fn remove_owner(&mut self, pkg_name: &str, username: &str) -> Result<(), String> {
        let rec = self
            .owners
            .get_mut(pkg_name)
            .ok_or_else(|| format!("Package '{pkg_name}' has no owner record"))?;
        if !rec.owners.iter().any(|o| o == username) {
            return Err(format!("User '{username}' is not an owner of '{pkg_name}'"));
        }
        if rec.owners.len() <= 1 {
            return Err(format!(
                "Cannot remove the last remaining owner '{username}' of '{pkg_name}'"
            ));
        }
        rec.owners.retain(|o| o != username);
        Ok(())
    }

    pub fn add_allowed_signer(&mut self, pkg_name: &str, pub_hex: &str) -> Result<(), String> {
        let norm = validate_ed25519_pub_hex(pub_hex, "signer_public_key")?;
        let rec = self
            .owners
            .entry(pkg_name.to_string())
            .or_insert_with(|| PackageOwnership {
                name: pkg_name.to_string(),
                owners: Vec::new(),
                allowed_signers: Vec::new(),
            });
        if !rec.allowed_signers.contains(&norm) {
            rec.allowed_signers.push(norm);
        }
        Ok(())
    }

    pub fn revoke_signer_globally(&mut self, pub_hex: &str) -> Result<(), String> {
        let norm = validate_ed25519_pub_hex(pub_hex, "revoked_signer")?;
        if !self.revoked_signers.contains(&norm) {
            self.revoked_signers.push(norm);
            self.revoked_signers.sort();
        }
        Ok(())
    }

    // ---- JSON Serialization ----

    pub fn users_to_json(&self) -> String {
        let arr: Vec<JsonValue> = self
            .users
            .values()
            .map(|u| {
                let mut m = HashMap::new();
                m.insert(
                    "username".to_string(),
                    JsonValue::String(u.username.clone()),
                );
                m.insert("role".to_string(), JsonValue::String(u.role.clone()));
                m.insert(
                    "orgs".to_string(),
                    JsonValue::Array(
                        u.orgs
                            .iter()
                            .map(|o| JsonValue::String(o.clone()))
                            .collect(),
                    ),
                );
                m.insert(
                    "created_at_ms".to_string(),
                    JsonValue::Number(u.created_at_ms as f64),
                );
                JsonValue::Object(m)
            })
            .collect();
        let mut root = HashMap::new();
        root.insert("users".to_string(), JsonValue::Array(arr));
        JsonValue::Object(root).to_json_string()
    }

    pub fn load_users_json(&mut self, raw: &str) -> Result<(), String> {
        let parsed = JsonParser::parse(raw).map_err(|e| format!("Invalid users.json: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "users.json root must be object".to_string())?;
        self.users.clear();
        if let Some(arr) = obj.get("users").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(uo) = item.as_object() else {
                    continue;
                };
                let username = uo
                    .get("username")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if username.is_empty() {
                    continue;
                }
                let role = uo
                    .get("role")
                    .and_then(|v| v.as_str())
                    .unwrap_or("user")
                    .to_string();
                let orgs = uo
                    .get("orgs")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let created_at_ms = uo
                    .get("created_at_ms")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or(0);
                self.users.insert(
                    username.clone(),
                    RegistryUser {
                        username,
                        role,
                        orgs,
                        created_at_ms,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn tokens_to_json(&self) -> String {
        let arr: Vec<JsonValue> = self
            .tokens
            .iter()
            .map(|t| {
                let mut m = HashMap::new();
                m.insert("id".to_string(), JsonValue::String(t.id.clone()));
                m.insert(
                    "username".to_string(),
                    JsonValue::String(t.username.clone()),
                );
                m.insert("name".to_string(), JsonValue::String(t.name.clone()));
                m.insert(
                    "salt_hex".to_string(),
                    JsonValue::String(t.salt_hex.clone()),
                );
                m.insert(
                    "token_hash".to_string(),
                    JsonValue::String(t.token_hash.clone()),
                );
                m.insert(
                    "scopes".to_string(),
                    JsonValue::Array(
                        t.scopes
                            .iter()
                            .map(|s| JsonValue::String(s.clone()))
                            .collect(),
                    ),
                );
                m.insert(
                    "allowed_packages".to_string(),
                    JsonValue::Array(
                        t.allowed_packages
                            .iter()
                            .map(|p| JsonValue::String(p.clone()))
                            .collect(),
                    ),
                );
                m.insert(
                    "created_at_ms".to_string(),
                    JsonValue::Number(t.created_at_ms as f64),
                );
                if let Some(exp) = t.expires_at_ms {
                    m.insert("expires_at_ms".to_string(), JsonValue::Number(exp as f64));
                }
                m.insert("revoked".to_string(), JsonValue::Bool(t.revoked));
                JsonValue::Object(m)
            })
            .collect();
        let mut root = HashMap::new();
        root.insert("tokens".to_string(), JsonValue::Array(arr));
        JsonValue::Object(root).to_json_string()
    }

    pub fn load_tokens_json(&mut self, raw: &str) -> Result<(), String> {
        let parsed = JsonParser::parse(raw).map_err(|e| format!("Invalid tokens.json: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "tokens.json root must be object".to_string())?;
        self.tokens.clear();
        if let Some(arr) = obj.get("tokens").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(to) = item.as_object() else {
                    continue;
                };
                let id = to
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let username = to
                    .get("username")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let salt_hex = to
                    .get("salt_hex")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let token_hash = to
                    .get("token_hash")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if id.is_empty() || username.is_empty() || token_hash.is_empty() {
                    continue;
                }
                let name = to
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("default")
                    .to_string();
                let scopes = to
                    .get("scopes")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let allowed_packages = to
                    .get("allowed_packages")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let created_at_ms = to
                    .get("created_at_ms")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or(0);
                let expires_at_ms = to
                    .get("expires_at_ms")
                    .and_then(|v| v.as_i64())
                    .and_then(|n| u64::try_from(n).ok());
                let revoked = matches!(to.get("revoked"), Some(JsonValue::Bool(true)));
                self.tokens.push(StoredApiToken {
                    id,
                    username,
                    name,
                    salt_hex,
                    token_hash,
                    scopes,
                    allowed_packages,
                    created_at_ms,
                    expires_at_ms,
                    revoked,
                });
            }
        }
        Ok(())
    }

    pub fn owners_to_json(&self) -> String {
        let arr: Vec<JsonValue> = self
            .owners
            .values()
            .map(|o| {
                let mut m = HashMap::new();
                m.insert("name".to_string(), JsonValue::String(o.name.clone()));
                m.insert(
                    "owners".to_string(),
                    JsonValue::Array(
                        o.owners
                            .iter()
                            .map(|u| JsonValue::String(u.clone()))
                            .collect(),
                    ),
                );
                m.insert(
                    "allowed_signers".to_string(),
                    JsonValue::Array(
                        o.allowed_signers
                            .iter()
                            .map(|s| JsonValue::String(s.clone()))
                            .collect(),
                    ),
                );
                JsonValue::Object(m)
            })
            .collect();
        let mut root = HashMap::new();
        root.insert("packages".to_string(), JsonValue::Array(arr));
        JsonValue::Object(root).to_json_string()
    }

    pub fn load_owners_json(&mut self, raw: &str) -> Result<(), String> {
        let parsed = JsonParser::parse(raw).map_err(|e| format!("Invalid owners.json: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "owners.json root must be object".to_string())?;
        self.owners.clear();
        if let Some(arr) = obj.get("packages").and_then(|v| v.as_array()) {
            for item in arr {
                let Some(po) = item.as_object() else {
                    continue;
                };
                let name = po
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                let owners = po
                    .get("owners")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let allowed_signers = po
                    .get("allowed_signers")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                self.owners.insert(
                    name.clone(),
                    PackageOwnership {
                        name,
                        owners,
                        allowed_signers,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn revoked_to_json(&self) -> String {
        let mut root = HashMap::new();
        root.insert(
            "revoked_signers".to_string(),
            JsonValue::Array(
                self.revoked_signers
                    .iter()
                    .map(|s| JsonValue::String(s.clone()))
                    .collect(),
            ),
        );
        JsonValue::Object(root).to_json_string()
    }

    pub fn load_revoked_json(&mut self, raw: &str) -> Result<(), String> {
        let parsed =
            JsonParser::parse(raw).map_err(|e| format!("Invalid revoked_signers.json: {e}"))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| "revoked_signers.json root must be object".to_string())?;
        self.revoked_signers = obj
            .get("revoked_signers")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_tenant_tokens_ownership_org_scopes_and_signer_pinning() {
        let mut store = RegistryAuthStore::default();
        store
            .add_or_update_user("alice", "user", vec!["@acme".to_string()])
            .unwrap();
        store.add_or_update_user("bob", "user", vec![]).unwrap();

        let (tok_a, secret_a) = store
            .create_token(
                "alice",
                "ci",
                vec!["publish".into(), "yank".into(), "owner".into()],
                vec![],
                Some(30),
            )
            .unwrap();
        assert!(secret_a.starts_with("syn_tok_"));
        assert!(!store.tokens_to_json().contains(&secret_a));

        let (tok_b, secret_b) = store
            .create_token("bob", "dev", vec!["publish".into()], vec![], None)
            .unwrap();

        let alice = store.authenticate_bearer(&secret_a, None).unwrap();
        let bob = store.authenticate_bearer(&secret_b, None).unwrap();

        let kp_a = syntra_provenance::ed25519::Ed25519KeyPair::from_seed([5u8; 32]);
        let kp_b = syntra_provenance::ed25519::Ed25519KeyPair::from_seed([6u8; 32]);

        // Bob cannot publish under @acme scope
        assert_eq!(
            store
                .authorize_and_claim_publish(&bob, "@acme/sdk", &kp_b.public_key_hex())
                .unwrap_err()
                .0,
            403
        );
        // Alice can publish & claim @acme/sdk with kp_a
        assert!(store
            .authorize_and_claim_publish(&alice, "@acme/sdk", &kp_a.public_key_hex())
            .is_ok());
        // Bob still blocked as non-owner
        assert_eq!(
            store
                .authorize_and_claim_publish(&bob, "@acme/sdk", &kp_a.public_key_hex())
                .unwrap_err()
                .0,
            403
        );
        // Alice delegates ownership to Bob, but Bob cannot publish with unpinned kp_b!
        store.add_owner("@acme/sdk", "bob").unwrap();
        assert_eq!(
            store
                .authorize_and_claim_publish(&bob, "@acme/sdk", &kp_b.public_key_hex())
                .unwrap_err()
                .0,
            403
        );
        // Adding kp_b to allowed_signers permits Bob
        store
            .add_allowed_signer("@acme/sdk", &kp_b.public_key_hex())
            .unwrap();
        assert!(store
            .authorize_and_claim_publish(&bob, "@acme/sdk", &kp_b.public_key_hex())
            .is_ok());

        // Revoking token immediately invalidates auth
        store.revoke_token(&tok_b.id, &bob).unwrap();
        assert!(store.authenticate_bearer(&secret_b, None).is_none());
        let _ = tok_a;
    }
}

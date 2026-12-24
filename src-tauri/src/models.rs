use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionMode {
    #[default]
    Strict,
    DefaultFallback,
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloseBehavior {
    #[default]
    Tray,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    #[default]
    Compromise,
    Draft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LanguageMode {
    #[default]
    System,
    ZhCn,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RouteStrategy {
    #[default]
    SshAlias,
    SshCommand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    #[default]
    Github,
    Gitlab,
    Gitee,
    Bitbucket,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    #[default]
    AllHost,
    OwnerGroup,
    SingleRepo,
    AliasOnly,
    Gitdir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Ssh,
    Scp,
    Https,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithm {
    #[default]
    Ed25519,
    Rsa,
    Ecdsa,
    Dsa,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToolPaths {
    pub git: Option<String>,
    pub ssh: Option<String>,
    pub ssh_keygen: Option<String>,
    pub ssh_add: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub language: LanguageMode,
    #[serde(default)]
    pub close_behavior: CloseBehavior,
    #[serde(default)]
    pub write_mode: WriteMode,
    #[serde(default)]
    pub tool_paths: ToolPaths,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub scan_roots: Vec<String>,
    #[serde(default = "default_scan_depth")]
    pub scan_max_depth: u32,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub preferred_terminal: Option<String>,
}

fn default_scan_depth() -> u32 {
    4
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            language: LanguageMode::System,
            close_behavior: CloseBehavior::Tray,
            write_mode: WriteMode::Compromise,
            tool_paths: ToolPaths::default(),
            onboarding_completed: false,
            scan_roots: Vec::new(),
            scan_max_depth: default_scan_depth(),
            auto_check_updates: true,
            preferred_terminal: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyPurpose {
    Git,
    SshHost,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyReference {
    pub profile_id: String,
    pub profile_name: String,
    pub profile_color: String,
    pub endpoint_id: String,
    pub endpoint_label: String,
    #[serde(default)]
    pub platform: PlatformKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyHostReference {
    pub host_id: String,
    pub host_name: String,
    pub alias: String,
    pub target_label: String,
}

/// Standalone non-Git SSH host (VPS / Linux server / bastion) managed purely in `~/.ssh/config`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshHost {
    pub id: String,
    pub name: String,
    pub alias: String,
    pub hostname: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_server_ssh_user")]
    pub user: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub key_path: String,
    #[serde(default = "default_true")]
    pub identities_only: bool,
    #[serde(default)]
    pub use_keychain: bool,
    #[serde(default)]
    pub add_keys_to_agent: bool,
    #[serde(default)]
    pub server_alive_interval: Option<u32>,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub notes: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_server_ssh_user() -> String {
    "root".to_string()
}

/// Layer 1: Independent SSH key metadata. Private key content is NEVER read or stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyMeta {
    pub id: String,
    pub filename: String,
    pub path: String,
    pub display_path: String,
    pub public_key_path: Option<String>,
    pub algorithm: KeyAlgorithm,
    pub bits: Option<u32>,
    pub fingerprint_sha256: Option<String>,
    pub comment: String,
    pub public_key_text: Option<String>,
    pub has_private_key: bool,
    pub permission_ok: bool,
    pub permission_mode: String,
    pub permission_detail: String,
    pub has_passphrase: Option<bool>,
    pub in_ssh_agent: bool,
    pub modified_at: Option<String>,
    pub referenced_by: Vec<KeyReference>,
    #[serde(default)]
    pub host_references: Vec<KeyHostReference>,
    #[serde(default)]
    pub external_host_references: Vec<String>,
    #[serde(default)]
    pub declared_purpose: Option<KeyPurpose>,
}

/// Layer 3: SSH endpoint attached to a Profile (1 Profile : N Endpoints).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshEndpoint {
    pub id: String,
    pub key_id: String,
    pub key_path: String,
    #[serde(default)]
    pub platform: PlatformKind,
    pub hostname: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_ssh_user")]
    pub user: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub is_default_host: bool,
    #[serde(default = "default_true")]
    pub identities_only: bool,
    #[serde(default)]
    pub use_keychain: bool,
    #[serde(default)]
    pub add_keys_to_agent: bool,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub custom_key_settings_url: Option<String>,
}

fn default_port() -> u16 {
    22
}

fn default_ssh_user() -> String {
    "git".to_string()
}

fn default_true() -> bool {
    true
}

/// Layer 4: Match scope defining how a Profile / Endpoint matches many repositories.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MatchScope {
    pub id: String,
    pub endpoint_id: Option<String>,
    pub kind: ScopeKind,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default = "default_protocols")]
    pub protocols: Vec<Protocol>,
    #[serde(default)]
    pub case_insensitive_variants: bool,
    #[serde(default)]
    pub auto_rewrite_url: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_protocols() -> Vec<Protocol> {
    vec![Protocol::Ssh, Protocol::Scp, Protocol::Https]
}

/// Layer 2: Git identity profile (1 Profile : N Endpoints, 1 Profile : N MatchScopes).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub color: String,
    pub git_user_name: String,
    pub git_user_email: String,
    #[serde(default)]
    pub route_strategy: RouteStrategy,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub endpoints: Vec<SshEndpoint>,
    #[serde(default)]
    pub scopes: Vec<MatchScope>,
    #[serde(default)]
    pub sign_commits: bool,
    #[serde(default)]
    pub signing_key_path: Option<String>,
    pub notes: Option<String>,
}

/// Compiled `includeIf` rule emitted to `~/.gitconfig`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitIncludeRule {
    pub id: String,
    pub sort_key: String,
    pub profile_id: String,
    pub profile_name: String,
    pub profile_color: String,
    pub scope_id: Option<String>,
    pub kind: RuleKind,
    pub condition: String,
    pub pattern: String,
    pub target_path: String,
    pub protocol: Option<Protocol>,
    pub auto_generated: bool,
    pub external: bool,
    #[serde(default)]
    pub after_managed_block: bool,
    #[serde(default)]
    pub resolved_name: Option<String>,
    #[serde(default)]
    pub resolved_email: Option<String>,
    pub enabled: bool,
    pub order_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    Gitdir,
    RemoteUrl,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomRule {
    pub id: String,
    pub profile_id: String,
    pub kind: RuleKind,
    pub pattern: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Full managed draft/persisted state (zero private key content).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedConfig {
    #[serde(default)]
    pub protection_mode: ProtectionMode,
    pub default_profile_id: Option<String>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub custom_rules: Vec<CustomRule>,
    #[serde(default)]
    pub managed_profile_ids: Vec<String>,
    #[serde(default)]
    pub disabled_rule_conditions: Vec<String>,
    /// Optional explicit user ordering of managed rules (`sort_key` = `<profile_id>::<condition>`).
    /// When empty, rules are automatically sorted from broadest to most specific.
    #[serde(default)]
    pub rule_order: Vec<String>,
    /// Standalone non-Git SSH hosts (VPS / Linux servers) emitted exclusively into `~/.ssh/config`.
    #[serde(default)]
    pub ssh_hosts: Vec<SshHost>,
    /// Optional declared key purpose per key filename (e.g. `id_ed25519_dmit` -> `ssh_host`)
    /// so freshly generated server keys are identified and filtered even before a host record is added.
    #[serde(default)]
    pub key_purposes: BTreeMap<String, KeyPurpose>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersistedStore {
    pub version: u32,
    pub config: ManagedConfig,
    pub settings: AppSettings,
    #[serde(default)]
    pub last_tests: BTreeMap<String, SshTestResult>,
}

/// Optional external line ranges to strip during Scenario C import or strict mode migration.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LineRange {
    /// 0-based inclusive start line
    pub start: usize,
    /// 0-based inclusive end line
    pub end: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StripInstructions {
    #[serde(default)]
    pub ssh_config_ranges: Vec<LineRange>,
    #[serde(default)]
    pub gitconfig_ranges: Vec<LineRange>,
    #[serde(default)]
    pub strip_external_global_user: bool,
}

/// SHA-256 hashes of native files for external-modification conflict checks.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileHashes {
    /// Map of normalized file path -> hex sha256 (empty string if file doesn't exist)
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLineKind {
    Context,
    Add,
    Remove,
    Hunk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Create,
    Modify,
    Delete,
    Unchanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub display_path: String,
    pub change_kind: FileChangeKind,
    pub additions: usize,
    pub deletions: usize,
    pub unified: String,
    pub lines: Vec<DiffLine>,
    pub original_content: String,
    pub proposed_content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationIssue {
    pub severity: IssueSeverity,
    pub code: String,
    pub message_zh: String,
    pub message_en: String,
    pub profile_id: Option<String>,
    pub endpoint_id: Option<String>,
    pub host: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffPreview {
    pub files: Vec<FileDiff>,
    pub total_changed: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
    pub issues: Vec<ValidationIssue>,
    pub has_errors: bool,
    pub base_hashes: FileHashes,
    pub compiled_rules: Vec<GitIncludeRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub snapshot_id: Option<String>,
    pub applied_files: Vec<String>,
    pub new_hashes: FileHashes,
    pub config: ManagedConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingScenario {
    Blank,
    SingleGlobal,
    ComplexExisting,
    AlreadyManaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshHostCategory {
    GitHost,
    NonGitHost,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredSshHost {
    pub id: String,
    pub patterns: Vec<String>,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: u16,
    pub identity_files: Vec<String>,
    pub identities_only: bool,
    pub use_keychain: bool,
    pub add_keys_to_agent: bool,
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    #[serde(default)]
    pub server_alive_interval: Option<u32>,
    #[serde(default)]
    pub managed_comment: Option<String>,
    pub category: SshHostCategory,
    pub reason: String,
    pub in_managed_block: bool,
    pub line_range: LineRange,
    pub raw_text: String,
    pub platform_guess: PlatformKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredIncludeIf {
    pub id: String,
    pub condition: String,
    pub path: String,
    pub resolved_name: Option<String>,
    pub resolved_email: Option<String>,
    pub resolved_ssh_command: Option<String>,
    #[serde(default)]
    pub resolved_signing_key: Option<String>,
    #[serde(default)]
    pub resolved_gpg_sign: bool,
    #[serde(default)]
    pub resolved_gpg_format_ssh: bool,
    pub in_managed_block: bool,
    #[serde(default)]
    pub after_managed_block: bool,
    pub line_range: LineRange,
    pub raw_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredGlobalUser {
    pub name: Option<String>,
    pub email: Option<String>,
    pub use_config_only: Option<bool>,
    pub in_managed_block: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryReport {
    pub scenario: OnboardingScenario,
    pub ssh_config_exists: bool,
    pub gitconfig_exists: bool,
    pub has_ssh_managed_block: bool,
    pub has_git_managed_block: bool,
    pub global_user: Option<DiscoveredGlobalUser>,
    pub ssh_hosts: Vec<DiscoveredSshHost>,
    pub git_host_count: usize,
    pub non_git_host_count: usize,
    pub include_ifs: Vec<DiscoveredIncludeIf>,
    pub key_count: usize,
    pub other_include_count: usize,
    pub recovered_config: Option<ManagedConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentHealth {
    pub os: String,
    pub arch: String,
    pub home_dir: String,
    pub ssh_dir: String,
    pub git_available: bool,
    pub git_version: Option<String>,
    pub git_version_supported: bool,
    pub git_path: Option<String>,
    pub ssh_available: bool,
    pub ssh_version: Option<String>,
    pub ssh_path: Option<String>,
    pub ssh_keygen_available: bool,
    pub ssh_agent_available: bool,
    pub ssh_dir_permission_ok: bool,
    pub ssh_dir_permission_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTestResult {
    pub endpoint_id: String,
    pub profile_id: String,
    pub target_host: String,
    pub success: bool,
    pub authenticated_user: Option<String>,
    pub exit_code: Option<i32>,
    pub latency_ms: u64,
    pub summary: String,
    pub raw_output: String,
    pub tested_at: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub verbose: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshResolvedConfig {
    pub input_host: String,
    pub hostname: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_files: Vec<String>,
    pub identities_only: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateKeyRequest {
    pub filename: String,
    pub algorithm: KeyAlgorithm,
    pub bits: Option<u32>,
    pub comment: String,
    pub passphrase: String,
    pub add_to_agent: bool,
    pub use_apple_keychain: bool,
    #[serde(default)]
    pub purpose: Option<KeyPurpose>,
}

impl std::fmt::Debug for GenerateKeyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GenerateKeyRequest")
            .field("filename", &self.filename)
            .field("algorithm", &self.algorithm)
            .field("bits", &self.bits)
            .field("comment", &self.comment)
            .field("passphrase", &"[REDACTED]")
            .field("add_to_agent", &self.add_to_agent)
            .field("use_apple_keychain", &self.use_apple_keychain)
            .field("purpose", &self.purpose)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileEntry {
    pub relative_name: String,
    pub original_path: String,
    pub display_path: String,
    pub existed: bool,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotMeta {
    pub id: String,
    pub created_at: String,
    pub reason: String,
    pub files: Vec<SnapshotFileEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    External,
    Managed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSegment {
    pub kind: SegmentKind,
    pub start_line: usize,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawConfigFileView {
    pub id: String,
    pub path: String,
    pub display_path: String,
    pub exists: bool,
    pub has_managed_block: bool,
    pub sha256: String,
    pub full_content: String,
    pub segments: Vec<ConfigSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchedRuleHit {
    pub rule: GitIncludeRule,
    pub effective_name: Option<String>,
    pub effective_email: Option<String>,
    pub is_winner: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteTestResult {
    pub input: String,
    pub detected_kind: String,
    pub extracted_host: Option<String>,
    pub hits: Vec<MatchedRuleHit>,
    pub winner_profile_id: Option<String>,
    pub winner_name: Option<String>,
    pub winner_email: Option<String>,
    pub fallback_used: bool,
    pub blocked_by_strict: bool,
    pub has_conflict: bool,
    pub ssh_resolved: Option<SshResolvedConfig>,
    #[serde(default)]
    pub detected_remote_url: Option<String>,
    #[serde(default)]
    pub ssh_via: Option<String>,
    #[serde(default)]
    pub rewritten_url: Option<String>,
    #[serde(default)]
    pub effective_host_alias: Option<String>,
    #[serde(default)]
    pub effective_endpoint_id: Option<String>,
    #[serde(default)]
    pub effective_key_path: Option<String>,
    #[serde(default)]
    pub ssh_command_preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapPayload {
    pub health: EnvironmentHealth,
    pub discovery: DiscoveryReport,
    pub config: ManagedConfig,
    pub settings: AppSettings,
    pub keys: Vec<SshKeyMeta>,
    pub compiled_rules: Vec<GitIncludeRule>,
    pub external_rules: Vec<GitIncludeRule>,
    pub external_hosts: Vec<DiscoveredSshHost>,
    pub issues: Vec<ValidationIssue>,
    pub base_hashes: FileHashes,
    pub last_tests: BTreeMap<String, SshTestResult>,
    pub system_locale: String,
    #[serde(default)]
    pub corrupt_store_backup: Option<String>,
}

// ── Phase 2: Local Repo Scanner, Batch Control & Smart Clone ───────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    Rule,
    LocalOverride,
    Global,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoRemote {
    pub name: String,
    pub url: String,
    pub push_url: Option<String>,
    pub protocol: String,
    pub host: Option<String>,
    pub resolved_hostname: Option<String>,
    pub resolved_port: Option<u16>,
    pub resolved_user: Option<String>,
    pub resolved_key_path: Option<String>,
    pub resolved_key_id: Option<String>,
    pub identities_only: bool,
    pub matched_profile_ids: Vec<String>,
    pub winner_profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedRepo {
    pub path: String,
    pub display_path: String,
    pub name: String,
    pub root_dir: String,
    pub is_worktree: bool,
    pub remotes: Vec<RepoRemote>,
    pub effective_name: Option<String>,
    pub effective_email: Option<String>,
    pub name_origin: Option<String>,
    pub email_origin: Option<String>,
    pub local_name: Option<String>,
    pub local_email: Option<String>,
    pub local_ssh_command: Option<String>,
    pub identity_source: IdentitySource,
    pub matched_profile_id: Option<String>,
    pub matched_profile_name: Option<String>,
    pub matched_profile_color: Option<String>,
    pub winning_rule_condition: Option<String>,
    pub resolved_key_ids: Vec<String>,
    pub has_conflict: bool,
    pub conflict_profile_ids: Vec<String>,
    pub ssh_identity_mismatch: bool,
    pub ssh_mismatch_detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentMergeSuggestion {
    pub parent_dir: String,
    pub display_parent_dir: String,
    pub profile_id: String,
    pub profile_name: String,
    pub profile_color: String,
    pub rule_patterns: Vec<String>,
    pub repo_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReposResult {
    pub repos: Vec<ScannedRepo>,
    pub scanned_roots: Vec<String>,
    pub skipped_dirs: usize,
    pub duration_ms: u64,
    pub merge_suggestions: Vec<ParentMergeSuggestion>,
    pub profile_repo_counts: BTreeMap<String, usize>,
    pub key_repo_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoSwitchMode {
    RewriteRemote,
    LocalOverride,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewriteUrlPreview {
    pub repo_path: String,
    pub repo_name: String,
    pub remote_name: String,
    pub old_url: String,
    pub new_url: Option<String>,
    pub can_rewrite: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRepoActionItem {
    pub repo_path: String,
    pub success: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRepoActionResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub items: Vec<BatchRepoActionItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenTargetApp {
    FileManager,
    Terminal,
    VsCode,
    Idea,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneUrlPreview {
    pub raw_url: String,
    pub valid: bool,
    pub detected_protocol: String,
    pub original_host: Option<String>,
    pub original_port: Option<u16>,
    pub repo_path_slug: Option<String>,
    pub suggested_dir_name: Option<String>,
    pub suggested_profile_id: Option<String>,
    pub rewritten_url: Option<String>,
    pub target_alias_used: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartCloneRequest {
    pub clone_url: String,
    pub parent_dir: String,
    pub folder_name: String,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub endpoint_id: Option<String>,
    #[serde(default)]
    pub use_ssh_command: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneProgressEvent {
    pub line: String,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartCloneResult {
    pub target_path: String,
    pub clone_url: String,
    pub duration_ms: u64,
    pub repo: ScannedRepo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDirStatus {
    pub path: String,
    pub display_path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub is_git_repo: bool,
    pub has_origin: bool,
    pub origin_url: Option<String>,
    pub current_branch: Option<String>,
    pub has_commits: bool,
    pub has_uncommitted_changes: bool,
    pub has_gitignore: bool,
    pub has_heavy_unignored_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRepoRequest {
    pub dir_path: String,
    pub remote_url: String,
    pub profile_id: String,
    pub branch: String,
    pub commit_message: String,
    pub bind_only: bool,
    pub create_commit: bool,
    pub replace_origin: bool,
    pub write_local_identity_if_unmatched: bool,
    #[serde(default)]
    pub endpoint_id: Option<String>,
    #[serde(default)]
    pub use_ssh_command: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishRepoResult {
    pub dir_path: String,
    pub remote_url: String,
    pub branch: String,
    pub initialized: bool,
    pub committed: bool,
    pub pushed: bool,
    pub used_local_identity: bool,
    pub duration_ms: u64,
    pub repo: ScannedRepo,
}

// ── Phase 3: JSON Rule Pack Import / Export (Zero Private Keys) ────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePack {
    pub schema: String,
    pub exported_at: String,
    pub app_version: String,
    #[serde(default)]
    pub protection_mode: ProtectionMode,
    pub default_profile_id: Option<String>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub custom_rules: Vec<CustomRule>,
    #[serde(default)]
    pub rule_order: Vec<String>,
    #[serde(default)]
    pub ssh_hosts: Vec<SshHost>,
    #[serde(default)]
    pub key_purposes: BTreeMap<String, KeyPurpose>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulePackImportMode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePackImportPlan {
    pub next_config: ManagedConfig,
    pub pack_exported_at: String,
    pub pack_app_version: String,
    pub total_in_pack: usize,
    pub added_profiles: Vec<String>,
    pub skipped_profiles: Vec<String>,
    pub renamed_profiles: Vec<String>,
    pub added_custom_rules: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledEditor {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledTerminal {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameKeyResult {
    pub config: ManagedConfig,
    pub keys: Vec<SshKeyMeta>,
    pub updated_endpoints: usize,
    pub updated_hosts: usize,
    pub updated_signing: usize,
    pub snapshot_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegeneratePublicKeyRequest {
    pub key_id: String,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub draft_config: Option<ManagedConfig>,
}

impl std::fmt::Debug for RegeneratePublicKeyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegeneratePublicKeyRequest")
            .field("key_id", &self.key_id)
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("comment", &self.comment)
            .field("draft_config", &self.draft_config.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegeneratePublicKeyResult {
    pub public_key_text: String,
    pub public_key_path: String,
    pub already_existed: bool,
    pub keys: Vec<SshKeyMeta>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportKeyRequest {
    pub source_path: String,
    pub filename: String,
    #[serde(default)]
    pub purpose: Option<KeyPurpose>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub draft_config: Option<ManagedConfig>,
}

impl std::fmt::Debug for ImportKeyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportKeyRequest")
            .field("source_path", &self.source_path)
            .field("filename", &self.filename)
            .field("purpose", &self.purpose)
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("draft_config", &self.draft_config.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportKeyResult {
    pub key: SshKeyMeta,
    pub keys: Vec<SshKeyMeta>,
    pub copied_sibling_pub: bool,
    pub generated_pub: bool,
    pub needs_passphrase_for_pub: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotStorageInfo {
    pub dir_path: String,
    pub display_path: String,
    pub count: usize,
    pub max_count: usize,
    pub total_bytes: u64,
}

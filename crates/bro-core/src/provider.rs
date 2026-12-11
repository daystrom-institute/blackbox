//! The `Provider` kernel: the provider taxonomy plus the *pure* facts about
//! each provider (identity, capabilities, model/effort catalog).
//!
//! This lives in `bro-core` so the thin fleet client (`bro-cli`) can name
//! providers and render model/effort selectors without linking the daemon
//! crate. The *daemon-logic* methods (arg building, event parsing, MCP filter
//! translation) are NOT here — they ride a `ProviderDispatch`-family trait
//! implemented in `blackbox`, because their bodies reach daemon-internal types.
//! Native execution lanes are documented in `design/orchestration/provider-lanes.md`.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Provider enum
// ---------------------------------------------------------------------------

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    strum::EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum Provider {
    /// GLM (Z.AI Coding Plan) through the `claude` CLI with
    /// `CLAUDE_CONFIG_DIR=~/.claude-zai`.
    #[strum(serialize = "glm")]
    Glm,
    /// DeepSeek through the `claude` CLI with `CLAUDE_CONFIG_DIR=~/.claude-ds`.
    Deepseek,
    /// MiniMax through the `claude` CLI with `CLAUDE_CONFIG_DIR=~/.claude-mm`.
    Minimax,
    /// Kimi (Moonshot AI) through the `claude` CLI with
    /// `CLAUDE_CONFIG_DIR=~/.claude-k` (the Kimi-for-Coding subscription
    /// endpoint).
    Kimi,
    /// Codex through one `codex app-server` per dispatch, fronted by the
    /// execution-host adapter. Accounts select a `CODEX_HOME`; the default account
    /// uses the app-server's own `~/.codex`.
    Codex,
    /// Antigravity through one `agy acp` server per dispatch, fronted by the
    /// execution-host adapter. The session runs in the executing user's own
    /// agy home, with that user's sign-in and customizations.
    Agy,
    /// Historical task/transcript identity. Not accepted for dispatch.
    #[serde(rename = "brodex")]
    #[strum(disabled)]
    LegacyBrodex,
    /// Historical task/transcript identity. Not accepted for dispatch.
    #[serde(rename = "vibebh", alias = "vibe-bh")]
    #[strum(disabled)]
    LegacyVibeBh,
    Workflow,
}

/// Capability tag advertised by providers and required by workflow
/// nodes. Workflow compile validates that every actor's resolved
/// provider stack covers the node's `requires` set; missing
/// capabilities are a hard compile error, not a silent downgrade.
///
/// Mirrors daystrom's `CapabilityTag` shape (see
/// `daystrom-mk2/src/Daystrom.AgentSdk/Providers/IAgentProvider.cs`)
/// — the lesson there was that silent fallback when a provider
/// can't honor a feature flag caused multi-hour debugging sessions.
/// Hard error at compile time is the right call.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    strum::EnumString,
    strum::AsRefStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Capability {
    /// Native JSON-schema-backed structured output. Codex
    /// (--output-schema), Claude (extension-passed schema).
    StructuredOutput,
    /// Image input (vision).
    Vision,
    /// Long context (≥1M tokens). Claude Opus 4.7 (built-in 1M),
    /// Claude Opus 4.6[1m] (1M variant). Smaller models excluded.
    LongContext,
    /// Native tool/function call dispatch (vs. text-only output).
    ToolUse,
    /// Session resume (`--resume <id>`). Used by every actor with
    /// `durable: true`.
    Resume,
}

/// The runtime a provider dispatches through. The daemon composes argv,
/// environment, control messages and event handling per lane, never per
/// provider: providers on one lane differ only in credentials and catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLane {
    /// One `claude -p` child per dispatch, stream-json on stdin and stdout.
    ClaudeCli,
    /// Native app-server RPC, owned by the execution-host adapter.
    Codex,
    /// Agent Client Protocol over `agy acp` stdio, owned by the
    /// execution-host adapter.
    Agy,
    /// Archival provider identity with no executable runtime.
    Retired,
    /// Daemon-internal workflow engine; no child process.
    Workflow,
}

impl Provider {
    pub const ALL: &[Provider] = &[
        Provider::Glm,
        Provider::Deepseek,
        Provider::Minimax,
        Provider::Kimi,
        Provider::Codex,
        Provider::Agy,
    ];

    pub fn is_dispatchable(&self) -> bool {
        matches!(
            self,
            Provider::Glm
                | Provider::Deepseek
                | Provider::Minimax
                | Provider::Kimi
                | Provider::Codex
                | Provider::Agy
        )
    }

    pub fn lane(&self) -> ProviderLane {
        match self {
            Provider::Glm | Provider::Deepseek | Provider::Minimax | Provider::Kimi => {
                ProviderLane::ClaudeCli
            }
            Provider::Codex => ProviderLane::Codex,
            Provider::Agy => ProviderLane::Agy,
            Provider::LegacyBrodex | Provider::LegacyVibeBh => ProviderLane::Retired,
            Provider::Workflow => ProviderLane::Workflow,
        }
    }

    /// The `claude` CLI config dir name under the execution home that holds
    /// this provider's credentials and endpoint.
    pub fn claude_config_dir_name(&self) -> Option<&'static str> {
        match self {
            Provider::Glm => Some(".claude-zai"),
            Provider::Deepseek => Some(".claude-ds"),
            Provider::Minimax => Some(".claude-mm"),
            Provider::Kimi => Some(".claude-k"),
            _ => None,
        }
    }

    /// Capabilities this provider offers regardless of model. Per-model
    /// overrides are NOT modeled today (matches daystrom's per-provider
    /// flag) — when that becomes a real distinction (e.g. only
    /// Opus 4.7 has true 1M context vs. 4.6's [1m] variant), promote
    /// `LongContext` to be model-keyed and update this method's signature
    /// to take a model id. (Effort validity *is* already model-keyed — see
    /// [`Provider::model_efforts`].)
    pub fn capabilities(&self) -> std::collections::HashSet<Capability> {
        use Capability::*;
        let v: &[Capability] = match self {
            // The app-server delivers structured output through the turn's
            // `outputSchema`.
            Provider::Codex => &[StructuredOutput, ToolUse, Resume],
            // The Agent Client Protocol carries no output schema, so
            // structured output is not offered on this lane.
            Provider::Agy => &[ToolUse, Resume],
            // All harness-backed providers support structured output via the
            // forced `final_result` terminal tool (transport-agnostic — works
            // for every tool-using provider).
            Provider::LegacyBrodex => &[],
            Provider::Glm => &[StructuredOutput, ToolUse, Resume],
            Provider::Deepseek => &[StructuredOutput, ToolUse, Resume],
            Provider::Minimax => &[StructuredOutput, ToolUse, Resume],
            // Kimi via the claude CLI (Anthropic transport). Structured output
            // delivered via the same forced `final_result` terminal tool.
            Provider::Kimi => &[StructuredOutput, ToolUse, Resume],
            // Mistral via bro-harness (chat-completions transport). Structured
            // output delivered via the same forced `final_result` terminal tool.
            Provider::LegacyVibeBh => &[],
            Provider::Workflow => &[],
        };
        v.iter().copied().collect()
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Glm => "glm",
            Self::Deepseek => "deepseek",
            Self::Minimax => "minimax",
            Self::Kimi => "kimi",
            Self::Codex => "codex",
            Self::Agy => "agy",
            Self::LegacyBrodex => "brodex",
            Self::LegacyVibeBh => "vibebh",
            Self::Workflow => "workflow",
        }
    }

    pub fn supports_resume(&self) -> bool {
        self.is_dispatchable()
    }

    pub fn is_streaming_json(&self) -> bool {
        self.is_dispatchable()
    }

    pub fn models(&self) -> &'static [ModelInfo] {
        models_for(*self)
    }

    /// The provider-wide effort catalog: every effort id any of this
    /// provider's models may support, carrying the human-facing descriptions.
    /// This is the *union*, not a per-model validity list — use
    /// [`Provider::model_efforts`] / [`Provider::model_effort_infos`] to get the
    /// set valid for a specific model (e.g. gpt-5.6 Sol/Terra expose `ultra`
    /// while Luna does not, and pre-5.6 codex models expose neither `max` nor
    /// `ultra`).
    pub fn efforts(&self) -> &'static [EffortInfo] {
        efforts_for(*self)
    }

    /// Effort ids valid for a specific model of this provider. Uses the model's
    /// declared override ([`ModelInfo::efforts`]) when non-empty, else the
    /// provider-wide effort set. Unknown model ids fall back to the
    /// provider-wide set (fail open — the allocator validates the model id
    /// separately).
    pub fn model_efforts(&self, model_id: &str) -> Vec<&'static str> {
        if let Some(mi) = self.models().iter().find(|m| m.id == model_id) {
            if !mi.efforts.is_empty() {
                return mi.efforts.to_vec();
            }
        }
        self.efforts().iter().map(|e| e.id).collect()
    }

    /// `EffortInfo` descriptions filtered to a specific model's valid effort
    /// set, preserving the provider-wide description ordering. For selector
    /// rendering (fleet cockpit) and roster enrichment.
    pub fn model_effort_infos(&self, model_id: &str) -> Vec<&'static EffortInfo> {
        let ids = self.model_efforts(model_id);
        self.efforts()
            .iter()
            .filter(|e| ids.iter().any(|id| *id == e.id))
            .collect()
    }

    /// Default effort for a specific model: the model's declared
    /// [`ModelInfo::default_effort`], else the provider effort flagged
    /// `default`, else the first provider effort.
    pub fn model_default_effort(&self, model_id: &str) -> Option<&'static str> {
        if let Some(mi) = self.models().iter().find(|m| m.id == model_id) {
            if let Some(d) = mi.default_effort {
                return Some(d);
            }
        }
        self.efforts()
            .iter()
            .find(|e| e.default)
            .or_else(|| self.efforts().first())
            .map(|e| e.id)
    }

    pub fn prompt_cache(&self) -> PromptCacheCapability {
        prompt_cache_for(*self)
    }
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Model/Effort catalog (pure static data)
// ---------------------------------------------------------------------------

/// serde predicate: skip serializing an empty static effort override so the
/// (common) inherit-from-provider case adds no noise to roster JSON.
fn effort_slice_is_empty(s: &&'static [&'static str]) -> bool {
    s.is_empty()
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: &'static str,
    pub description: &'static str,
    pub default: bool,
    /// Effort ids valid for THIS model, overriding the provider-wide effort
    /// list. Empty ⇒ inherit the provider's [`Provider::efforts`]. This is the
    /// model-keyed effort control: gpt-5.6 Sol/Terra expose `ultra`, Luna
    /// exposes `max` but not `ultra`, and pre-5.6 codex models expose neither.
    #[serde(default, skip_serializing_if = "effort_slice_is_empty")]
    pub efforts: &'static [&'static str],
    /// This model's default effort id. `None` ⇒ fall back to the provider
    /// effort flagged `default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffortInfo {
    pub id: &'static str,
    pub description: &'static str,
    pub default: bool,
}

/// Provider-level prompt/cache reuse capability advertised to schedulers and
/// cost-aware callers. This is catalog metadata only; allocator policy chooses
/// whether and how to use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptCacheCapability {
    /// Anthropic Messages-compatible `cache_control` breakpoints are emitted by
    /// the provider runtime; cache read/write counters are parsed when returned.
    AnthropicCacheControl,
    /// OpenAI Responses-style server-side prompt caching reports cached input in
    /// `input_tokens_details.cached_tokens`; no explicit breakpoint is sent.
    OpenAiPromptTokenDetails,
    /// Chat Completions-style server-side prompt caching is enabled with a
    /// stable `prompt_cache_key`; cached input is reported in
    /// `prompt_tokens_details.cached_tokens`.
    ChatCompletionsPromptCacheKey,
    /// Server-side implicit caching with no request-side control; cached
    /// input is reported per prompt as `cachedReadTokens`.
    ImplicitCachedReadTokens,
    /// No known explicit context-reuse or cache-reporting surface for this
    /// provider/transport.
    NoneKnown,
}

fn models_for(provider: Provider) -> &'static [ModelInfo] {
    match provider {
        Provider::Glm => GLM_MODELS,
        Provider::Deepseek => DEEPSEEK_MODELS,
        Provider::Minimax => MINIMAX_MODELS,
        Provider::Kimi => KIMI_MODELS,
        Provider::Codex => CODEX_MODELS,
        Provider::Agy => AGY_MODELS,
        Provider::LegacyBrodex | Provider::LegacyVibeBh => &[],
        Provider::Workflow => &[],
    }
}

fn efforts_for(provider: Provider) -> &'static [EffortInfo] {
    match provider {
        Provider::Glm | Provider::Minimax => CLAUDE_EFFORTS,
        Provider::Deepseek => DEEPSEEK_EFFORTS,
        Provider::Kimi => KIMI_EFFORTS,
        Provider::Codex => CODEX_EFFORTS,
        Provider::Agy => AGY_EFFORTS,
        Provider::LegacyBrodex | Provider::LegacyVibeBh => &[],
        Provider::Workflow => &[],
    }
}

fn prompt_cache_for(provider: Provider) -> PromptCacheCapability {
    match provider {
        Provider::Glm | Provider::Deepseek | Provider::Minimax | Provider::Kimi => {
            PromptCacheCapability::AnthropicCacheControl
        }
        Provider::Codex => PromptCacheCapability::OpenAiPromptTokenDetails,
        Provider::Agy => PromptCacheCapability::ImplicitCachedReadTokens,
        Provider::LegacyBrodex | Provider::LegacyVibeBh => PromptCacheCapability::NoneKnown,
        Provider::Workflow => PromptCacheCapability::NoneKnown,
    }
}

static CLAUDE_EFFORTS: &[EffortInfo] = &[
    EffortInfo {
        id: "low",
        description: "Light reasoning",
        default: false,
    },
    EffortInfo {
        id: "medium",
        description: "Balanced speed and depth",
        default: false,
    },
    EffortInfo {
        id: "high",
        description: "Greater depth for complex problems",
        default: false,
    },
    EffortInfo {
        id: "xhigh",
        description: "Extended reasoning depth",
        default: true,
    },
    EffortInfo {
        id: "max",
        description: "Maximum reasoning depth",
        default: false,
    },
];

static GLM_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "glm-5.4",
        description: "Z.AI Coding Plan flagship GLM model via Claude Code",
        default: true,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5.3",
        description: "Prior flagship GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5.3-flash",
        description: "Z.AI Coding Plan native multimodal GLM 5.3 Flash",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5.2",
        description: "Earlier flagship GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5.1",
        description: "Earlier flagship GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5",
        description: "General-purpose frontier GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5-turbo",
        description: "Fast high-end GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.7",
        description: "Strong balanced GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.7-flashx",
        description: "Cheap accelerated GLM-4.7 variant via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.6",
        description: "Previous balanced GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.5",
        description: "Balanced GLM-4.5 model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.5-air",
        description: "Low-cost helper model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.5v",
        description: "Vision-capable GLM-4.5 model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.6v",
        description: "Vision-capable GLM-4.6 model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.7-flash",
        description: "Free GLM-4.7 flash model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-4.5-flash",
        description: "Free GLM flash model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "glm-5v-turbo",
        description: "Vision-capable GLM model via Claude Code",
        default: false,
        efforts: &[],
        default_effort: None,
    },
];

// DeepSeek defaults to high. Keep accepted compatibility values for existing
// pins, labeled as aliases of the native effort levels.
// https://api-docs.deepseek.com/guides/thinking_mode/
static DEEPSEEK_EFFORTS: &[EffortInfo] = &[
    EffortInfo {
        id: "low",
        description: "Light reasoning",
        default: false,
    },
    EffortInfo {
        id: "medium",
        description: "Compatibility alias for high reasoning",
        default: false,
    },
    EffortInfo {
        id: "high",
        description: "High reasoning (DeepSeek default)",
        default: true,
    },
    EffortInfo {
        id: "xhigh",
        description: "Compatibility alias for high reasoning",
        default: false,
    },
    EffortInfo {
        id: "max",
        description: "Maximum reasoning depth",
        default: false,
    },
];

static DEEPSEEK_MODELS: &[ModelInfo] = &[
    // Canonical API name for V4.1 Flash; the versioned V4 Flash names are
    // compatibility aliases. https://api-docs.deepseek.com/quick_start/pricing/
    ModelInfo {
        id: "deepseek-flash",
        description: "DeepSeek V4.1 Flash, vision and 1M context via the claude CLI",
        default: true,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "deepseek-v4-pro",
        description: "DeepSeek V4 Pro via the claude CLI (legacy model)",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "deepseek-v4-flash",
        description: "Legacy alias for DeepSeek V4.1 Flash via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "deepseek-v4-flash-vision-exp",
        description: "Legacy vision alias for DeepSeek V4.1 Flash via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "deepseek-reasoner",
        description: "Legacy DeepSeek reasoning model via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "deepseek-chat",
        description: "Legacy DeepSeek chat model via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
];

static MINIMAX_MODELS: &[ModelInfo] = &[ModelInfo {
    id: "MiniMax-M3",
    description: "MiniMax M3 via Anthropic-compatible claude CLI transport",
    default: true,
    efforts: &[],
    default_effort: None,
}];

// The 2026-07-19 wire probe against the Kimi-for-Coding Anthropic endpoint
// established bare `k3` as the upstream id: Claude Code slot ids `k3[1m]` /
// `kimi-k3[1m]` were rejected, with the 1M window opened by the context-1m beta
// header (see exec_args::normalize_model_for_provider). The current release ids
// and effort defaults below follow Kimi's official model configuration checked
// on 2026-10-25. Older ids remain available for existing brofiles. The Moonshot
// platform pay-as-you-go endpoint is a separate credential lane from ~/.claude-k.
static KIMI_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "k3.1-pro",
        description: "Kimi K3.1 Pro thinking-only flagship, up to 1M context via the claude CLI",
        default: true,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "k3.1-pro-highspeed",
        description: "Kimi K3.1 Pro Highspeed thinking-only variant, up to 1M context via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "k3",
        description: "Kimi K3 previous-generation flagship, up to 1M context via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "k3-256k",
        description: "Kimi K3 with a 256K context window via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "kimi-for-coding",
        description: "Kimi K2.8 Preview, up to 1M context via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: Some("max"),
    },
    ModelInfo {
        id: "kimi-for-coding-highspeed",
        description: "Kimi K2.7 Code Highspeed canonical model id, 256K via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "kimi-k2.7-code",
        description: "Kimi K2.7 Code, 256K coding model via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "kimi-k2.7-code-highspeed",
        description: "Kimi K2.7 Code high-speed variant, 256K via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "kimi-k2.6",
        description: "Kimi K2.6 general-purpose, 256K via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "kimi-k2.5",
        description: "Kimi K2.5 prior-generation, 256K via the claude CLI",
        default: false,
        efforts: &[],
        default_effort: None,
    },
];

// Claude CLI maps medium to high and xhigh to max. The provider-wide max
// fallback preserves older entries; current models declare their documented
// defaults individually.
static KIMI_EFFORTS: &[EffortInfo] = &[
    EffortInfo {
        id: "low",
        description: "Light reasoning",
        default: false,
    },
    EffortInfo {
        id: "medium",
        description: "Balanced speed and depth",
        default: false,
    },
    EffortInfo {
        id: "high",
        description: "Greater depth for complex problems",
        default: false,
    },
    EffortInfo {
        id: "xhigh",
        description: "Extended reasoning depth",
        default: false,
    },
    EffortInfo {
        id: "max",
        description: "Maximum reasoning depth",
        default: true,
    },
];

// Codex uses the Codex/ChatGPT catalog's model-keyed effort levels, which
// differ from the public API. Astra, Sol, and Terra expose `ultra`; Luna
// stops at `max`. GPT-6.3 Astra adds `persistent` above `ultra`. Pre-5.6
// models keep their established effort set.
const CODEX_PRE_56_EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh"];
const CODEX_ULTRA_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];
const CODEX_PERSISTENT_EFFORTS: &[&str] = &[
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];
const CODEX_LUNA_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

static CODEX_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "gpt-6.3-astra",
        description: "GPT-6.3 Astra: most capable and intuitive model",
        default: false,
        efforts: CODEX_PERSISTENT_EFFORTS,
        default_effort: Some("low"),
    },
    ModelInfo {
        id: "gpt-6.2-sol",
        description: "GPT-6.2 Sol: fast, go-to model for coding and everyday work",
        default: true,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("low"),
    },
    ModelInfo {
        id: "gpt-6.2-astra",
        description: "GPT-6.2 Astra: previous generation Astra model for complex coding and professional work",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("low"),
    },
    ModelInfo {
        id: "gpt-6.1-sol",
        description: "GPT-6.1 Sol: previous generation workhorse model for coding and everyday work",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("low"),
    },
    ModelInfo {
        id: "gpt-6-astra",
        description: "GPT-6 Astra: most capable model for complex, demanding work",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-6-sol",
        description: "GPT-6 Sol: previous generation workhorse model",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-6-luna",
        description: "GPT-6 Luna: fast and affordable model for easier tasks",
        default: false,
        efforts: CODEX_LUNA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.6-sol",
        description: "GPT-5.6 Sol: frontier agentic coding model (Sol/Terra/Luna tier: frontier)",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.6-terra",
        description: "GPT-5.6 Terra: balanced agentic coding model for everyday work (tier: balanced)",
        default: false,
        efforts: CODEX_ULTRA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.6-luna",
        description: "GPT-5.6 Luna: fast and affordable agentic coding model (tier: fast; no `ultra`)",
        default: false,
        efforts: CODEX_LUNA_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.5",
        description: "Prior frontier agentic coding model (subsumes codex flavor)",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.5-mini",
        description: "Smaller 5.5-family model (API-direct only; not available on ChatGPT account)",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.4",
        description: "Prior-generation frontier agentic coding model (subsumes codex flavor)",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.4-mini",
        description: "Smaller 5.4-family model",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.3-codex",
        description: "Frontier Codex-optimized agentic coding model",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.3-codex-spark",
        description: "Ultra-fast coding model",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "gpt-5.2-codex",
        description: "Frontier agentic coding model",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.2",
        description: "Optimized for professional work and long-running agents",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.1-codex-max",
        description: "Deep and fast reasoning, xhigh effort",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
    ModelInfo {
        id: "gpt-5.1-codex-mini",
        description: "Cheaper, faster, less capable",
        default: false,
        efforts: CODEX_PRE_56_EFFORTS,
        default_effort: Some("medium"),
    },
];

// Provider-wide union of every effort id any codex model may support — the
// description source for `Provider::efforts()` and the fallback for models
// without a specific override. Per-model validity is enforced via
// `ModelInfo::efforts` (see `CODEX_*_EFFORTS` above).
static CODEX_EFFORTS: &[EffortInfo] = &[
    EffortInfo {
        id: "minimal",
        description: "Fastest, fewest reasoning tokens",
        default: false,
    },
    EffortInfo {
        id: "low",
        description: "Light reasoning",
        default: false,
    },
    EffortInfo {
        id: "medium",
        description: "Balanced speed and depth",
        default: true,
    },
    EffortInfo {
        id: "high",
        description: "Greater depth for complex problems",
        default: false,
    },
    EffortInfo {
        id: "xhigh",
        description: "Extra high reasoning depth (gpt-5.4 / gpt-5.5 / gpt-5.1-codex-max / gpt-5.2-codex)",
        default: false,
    },
    EffortInfo {
        id: "max",
        description: "Maximum reasoning depth for the hardest problems",
        default: false,
    },
    EffortInfo {
        id: "ultra",
        description: "Maximum reasoning with automatic task delegation",
        default: false,
    },
    EffortInfo {
        id: "persistent",
        description: "Keeps working on long-running tasks (gpt-6.3-astra)",
        default: false,
    },
];

// Model ids are the values of the ACP session's `model` option; efforts are
// the values of its `thought_level` option, which each model offers its own
// subset of. A model that lists no efforts here has no thinking levels: the
// adapter sets none for it.
static AGY_EFFORTS: &[EffortInfo] = &[
    EffortInfo {
        id: "low",
        description: "Light reasoning",
        default: false,
    },
    EffortInfo {
        id: "medium",
        description: "Balanced speed and depth",
        default: false,
    },
    EffortInfo {
        id: "high",
        description: "Greater depth for complex problems",
        default: true,
    },
    EffortInfo {
        id: "xhigh",
        description: "Extended reasoning depth",
        default: false,
    },
];

const AGY_EFFORTS_TO_HIGH: &[&str] = &["low", "medium", "high"];
const AGY_EFFORTS_TO_XHIGH: &[&str] = &["low", "medium", "high", "xhigh"];

static AGY_MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "gemini-4-neon",
        description: "Gemini 4 Neon via Antigravity",
        default: true,
        efforts: AGY_EFFORTS_TO_XHIGH,
        default_effort: Some("high"),
    },
    ModelInfo {
        id: "gemini-4-carbon",
        description: "Gemini 4 Carbon via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_HIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-4-argon",
        description: "Gemini 4 Argon via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_HIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-4-hydrogen",
        description: "Gemini 4 Hydrogen via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_XHIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-pro-orchestrator-neon",
        description: "Orchestrator (Neon) via Antigravity; no thinking levels",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-pro-orchestrator",
        description: "Orchestrator (Carbon) via Antigravity; no thinking levels",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-pro-orchestrator-argon",
        description: "Orchestrator (Argon) via Antigravity; no thinking levels",
        default: false,
        efforts: &[],
        default_effort: None,
    },
    ModelInfo {
        id: "gemini-3.8-flash",
        description: "Gemini 3.8 Flash via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_HIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "claude-opus-5-5",
        description: "Claude Opus 5.5 via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_HIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "claude-sonnet-5-5",
        description: "Claude Sonnet 5.5 via Antigravity",
        default: false,
        efforts: AGY_EFFORTS_TO_HIGH,
        default_effort: None,
    },
    ModelInfo {
        id: "gpt-oss-120b-medium",
        description: "GPT-OSS 120B via Antigravity; no thinking levels",
        default: false,
        efforts: &[],
        default_effort: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_flash_catalog_uses_canonical_model_and_native_efforts() {
        let provider = Provider::Deepseek;
        let defaults: Vec<_> = provider.models().iter().filter(|m| m.default).collect();
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[0].id, "deepseek-flash");
        assert_eq!(
            provider.model_efforts("deepseek-flash"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            provider.model_default_effort("deepseek-flash"),
            Some("high")
        );
        assert_eq!(
            provider
                .model_effort_infos("deepseek-flash")
                .iter()
                .map(|e| e.id)
                .collect::<Vec<_>>(),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            provider
                .model_effort_infos("deepseek-flash")
                .iter()
                .find(|e| e.default)
                .map(|e| e.id),
            Some("high")
        );
        // Existing pins keep their accepted compatibility effort values.
        for legacy in ["deepseek-v4-pro", "deepseek-v4-flash"] {
            assert!(provider.models().iter().any(|m| m.id == legacy));
            assert!(provider.model_efforts(legacy).contains(&"medium"));
        }
    }

    #[test]
    fn prompt_cache_capability_tracks_transport_surfaces() {
        assert_eq!(
            Provider::Minimax.prompt_cache(),
            PromptCacheCapability::AnthropicCacheControl
        );
        assert_eq!(
            Provider::Deepseek.prompt_cache(),
            PromptCacheCapability::AnthropicCacheControl
        );
        assert_eq!(
            Provider::Codex.prompt_cache(),
            PromptCacheCapability::OpenAiPromptTokenDetails
        );
        assert_eq!(
            Provider::LegacyVibeBh.prompt_cache(),
            PromptCacheCapability::NoneKnown
        );
    }

    #[test]
    fn codex_variants_are_catalogued_with_keyed_efforts() {
        let models = Provider::Codex.models();
        // The current Sol is the default codex model.
        let default_model = models.iter().find(|m| m.default).unwrap();
        assert_eq!(default_model.id, "gpt-6.2-sol");
        assert_eq!(models.iter().filter(|m| m.default).count(), 1);
        for slug in [
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.1-sol",
            "gpt-6-astra",
            "gpt-6-sol",
            "gpt-6-luna",
            "gpt-5.6-sol",
            "gpt-5.6-terra",
            "gpt-5.6-luna",
        ] {
            assert!(
                models.iter().any(|m| m.id == slug),
                "missing Codex model {slug}"
            );
        }
    }

    #[test]
    fn codex_rides_its_own_lane_with_the_codex_catalog() {
        let p = Provider::Codex;
        assert_eq!(p.lane(), ProviderLane::Codex);
        assert_eq!(p.as_str(), "codex");
        assert_eq!("codex".parse::<Provider>().unwrap(), Provider::Codex);
        assert_eq!(
            serde_json::from_value::<Provider>(serde_json::json!("codex")).unwrap(),
            Provider::Codex
        );
        assert_eq!(serde_json::to_value(p).unwrap(), "codex");
        assert!(Provider::ALL.contains(&p));
        assert!(p.is_dispatchable());

        assert_eq!(
            p.model_efforts("gpt-6-luna"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            p.prompt_cache(),
            PromptCacheCapability::OpenAiPromptTokenDetails
        );
        assert!(p.capabilities().contains(&Capability::StructuredOutput));
    }

    #[test]
    fn agy_rides_its_own_lane_and_defaults_to_neon_high() {
        let p = Provider::Agy;
        assert_eq!(p.lane(), ProviderLane::Agy);
        assert_eq!(p.as_str(), "agy");
        assert_eq!("agy".parse::<Provider>().unwrap(), Provider::Agy);
        assert_eq!(
            serde_json::from_value::<Provider>(serde_json::json!("agy")).unwrap(),
            Provider::Agy
        );
        assert_eq!(serde_json::to_value(p).unwrap(), "agy");
        assert!(Provider::ALL.contains(&p));
        assert!(p.is_dispatchable());
        assert!(p.supports_resume());
        assert_eq!(p.claude_config_dir_name(), None);

        assert_eq!(p.models().iter().filter(|m| m.default).count(), 1);
        let default_model = p.models().iter().find(|m| m.default).unwrap();
        assert_eq!(default_model.id, "gemini-4-neon");
        assert_eq!(p.model_default_effort("gemini-4-neon"), Some("high"));
        assert_eq!(
            p.model_efforts("gemini-4-neon"),
            ["low", "medium", "high", "xhigh"]
        );
        assert_eq!(
            p.model_efforts("gemini-3.8-flash"),
            ["low", "medium", "high"]
        );
        assert_eq!(p.model_default_effort("claude-opus-5-5"), Some("high"));
        assert!(!p.capabilities().contains(&Capability::StructuredOutput));
        assert!(p.capabilities().contains(&Capability::Resume));
        assert_eq!(
            p.prompt_cache(),
            PromptCacheCapability::ImplicitCachedReadTokens
        );
    }

    #[test]
    fn ultra_is_model_keyed_sol_terra_yes_luna_no() {
        let p = Provider::Codex;
        for model in ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.1-sol", "gpt-6-sol"] {
            assert_eq!(
                p.model_efforts(model),
                ["low", "medium", "high", "xhigh", "max", "ultra"]
            );
        }
        assert_eq!(
            p.model_efforts("gpt-6-luna"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            p.model_efforts("gpt-6-astra"),
            ["low", "medium", "high", "xhigh", "max", "ultra"]
        );
        assert!(p.model_efforts("gpt-5.6-sol").contains(&"ultra"));
        assert!(p.model_efforts("gpt-5.6-terra").contains(&"ultra"));
        // Luna supports `max` but not `ultra`.
        assert!(p.model_efforts("gpt-5.6-luna").contains(&"max"));
        assert!(!p.model_efforts("gpt-5.6-luna").contains(&"ultra"));
        // Pre-5.6 models expose neither.
        assert!(!p.model_efforts("gpt-5.5").contains(&"max"));
        assert!(!p.model_efforts("gpt-5.5").contains(&"ultra"));
    }

    #[test]
    fn persistent_is_keyed_to_gpt_63_astra() {
        let p = Provider::Codex;
        assert_eq!(
            p.model_efforts("gpt-6.3-astra"),
            [
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "ultra",
                "persistent"
            ]
        );
        assert_eq!(p.model_default_effort("gpt-6.3-astra"), Some("low"));
        assert!(
            p.model_effort_infos("gpt-6.3-astra")
                .iter()
                .any(|e| e.id == "persistent")
        );
        for model in p.models().iter().filter(|m| m.id != "gpt-6.3-astra") {
            assert!(
                !p.model_efforts(model.id).contains(&"persistent"),
                "{} must not expose persistent",
                model.id
            );
        }
    }

    #[test]
    fn model_effort_infos_filters_to_model_and_default_resolves() {
        let p = Provider::Codex;
        let luna = p.model_effort_infos("gpt-5.6-luna");
        assert!(luna.iter().any(|e| e.id == "max"));
        assert!(!luna.iter().any(|e| e.id == "ultra"));
        assert_eq!(p.model_default_effort("gpt-5.6-sol"), Some("medium"));
        assert_eq!(p.model_default_effort("gpt-6-astra"), Some("medium"));
        assert_eq!(p.model_default_effort("gpt-6.2-sol"), Some("low"));
        assert_eq!(p.model_default_effort("gpt-6.2-astra"), Some("low"));
        assert_eq!(p.model_default_effort("gpt-6.1-sol"), Some("low"));
        assert_eq!(p.model_default_effort("gpt-6-sol"), Some("medium"));
        assert_eq!(p.model_default_effort("gpt-6-luna"), Some("medium"));
        let sol = p.model_effort_infos("gpt-6.1-sol");
        assert!(sol.iter().any(|e| e.id == "ultra"));
        assert!(
            !p.model_effort_infos("gpt-6-luna")
                .iter()
                .any(|e| e.id == "ultra")
        );
        assert_eq!(p.model_default_effort("gpt-5.3-codex-spark"), Some("high"));
    }

    #[test]
    fn glm_catalog_defaults_to_glm_54_and_keeps_flash_selectable() {
        let models = Provider::Glm.models();
        assert_eq!(models.iter().filter(|model| model.default).count(), 1);
        assert_eq!(
            models.iter().find(|model| model.default).unwrap().id,
            "glm-5.4"
        );
        assert!(models.iter().any(|model| model.id == "glm-5.3"));
        let flash = models
            .iter()
            .find(|model| model.id == "glm-5.3-flash")
            .unwrap();
        assert!(!flash.default);
        assert!(Provider::Glm.model_efforts(flash.id).contains(&"max"));
    }

    #[test]
    fn kimi_catalog_defaults_to_k31_and_tracks_effort_defaults() {
        let p = Provider::Kimi;
        assert_eq!(p.models().iter().filter(|m| m.default).count(), 1);
        let default_model = p.models().iter().find(|m| m.default).unwrap();
        assert_eq!(default_model.id, "k3.1-pro");
        for id in [
            "k3.1-pro",
            "k3.1-pro-highspeed",
            "k3",
            "k3-256k",
            "kimi-for-coding",
            "kimi-for-coding-highspeed",
            "kimi-k2.7-code",
            "kimi-k2.7-code-highspeed",
            "kimi-k2.6",
            "kimi-k2.5",
        ] {
            assert!(p.models().iter().any(|m| m.id == id), "missing {id}");
        }
        for id in ["k3.1-pro", "k3.1-pro-highspeed", "k3", "k3-256k"] {
            assert_eq!(p.model_default_effort(id), Some("high"), "{id}");
        }
        assert_eq!(p.model_default_effort("kimi-for-coding"), Some("max"));
        assert_eq!(
            p.model_efforts("k3.1-pro"),
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            p.prompt_cache(),
            PromptCacheCapability::AnthropicCacheControl
        );
        assert!(p.supports_resume());
        assert!(Provider::ALL.contains(&Provider::Kimi));
    }

    #[test]
    fn unknown_model_falls_back_to_provider_wide_efforts() {
        let p = Provider::Codex;
        let wide: Vec<&str> = p.efforts().iter().map(|e| e.id).collect();
        assert_eq!(p.model_efforts("gpt-does-not-exist"), wide);
        // Providers with uniform efforts inherit for every model.
        let glm_wide: Vec<&str> = Provider::Glm.efforts().iter().map(|e| e.id).collect();
        assert_eq!(Provider::Glm.model_efforts("glm-5.2"), glm_wide);
    }
}

#[cfg(test)]
mod retirement_tests {
    use super::*;
    #[test]
    fn removed_providers_are_archive_only() {
        for (name, identity) in [
            ("brodex", Provider::LegacyBrodex),
            ("vibebh", Provider::LegacyVibeBh),
            ("vibe-bh", Provider::LegacyVibeBh),
        ] {
            assert!(name.parse::<Provider>().is_err());
            assert!(!Provider::ALL.contains(&identity));
            assert!(!identity.is_dispatchable());
            assert!(!identity.supports_resume());
            assert!(identity.models().is_empty());
            assert!(identity.efforts().is_empty());
            assert_eq!(identity.lane(), ProviderLane::Retired);
            assert_eq!(
                serde_json::from_value::<Provider>(serde_json::json!(name)).unwrap(),
                identity
            );
        }
    }
}

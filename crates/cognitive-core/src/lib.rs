//! Cognitive core for the Valentina live presenter.
//!
//! This crate holds the parts of the show that decide **what to do next** instead of scripting it:
//!
//! - [`perception`]: the compact environment snapshot the model reasons over (clock, chat, screen, memory hints).
//! - [`decision`]: the compact decision frame the model emits before it speaks, plus its strict validation.
//! - [`memory`]: the hybrid memory (immediate, episodic, per-user, semantic, continuity) with JSON persistence.
//! - [`scheduler`]: adaptive pacing, commercial cooldown, rate/token guards and prepared-decision invalidation.
//! - [`portal`]: the verified route catalog of the demo portal (screens Valentina can open and explain).
//! - [`prompt`]: persona, operating rules, protocol contract and verified knowledge injected into the LLM.
//! - [`quality`]: transcript-level naturalness metrics used by the conversation evaluations.
//! - [`timeutil`]: Peruvian civil clock without an external date crate.
//!
//! The crate is synchronous and side-effect free except for memory persistence, so the orchestrator can host it
//! inside its existing async runtime without extra dependencies.

pub mod company_flow;
pub mod decision;
pub mod demo_flow;
pub mod memory;
pub mod opening;
pub mod perception;
pub mod portal;
pub mod prompt;
pub mod quality;
pub mod scheduler;
pub mod session_flow;
pub mod timeutil;
pub mod tour;
pub mod users_flow;

pub use decision::{
    parse_header_line, Capability, Decision, DecisionHeader, DecisionSource, FrameParser,
    HeaderError, Mood, OfferIntent, PROTOCOL_TAG,
};
pub use demo_flow::SaleStep;
pub use memory::{Episode, EpisodeKind, Exchange, MemoryContext, MemoryStore, Role, UserProfile};
pub use perception::{CommentView, Importance, Perception, Trigger, ViewerView};
pub use portal::{PortalCatalog, PortalRoute};
pub use prompt::{
    build_decision_prompt, build_system_prompt, is_complex_question, CommercialConfig,
};
pub use quality::{
    evaluate_transcript, QualityReport, QualityThresholds, Speaker, TurnKind, TurnRecord,
};
pub use scheduler::{Admission, CognitiveScheduler, IdleKind, SchedulerConfig, SchedulerSnapshot};
pub use timeutil::{date_es, duration_es, peru_datetime, time_es, unix_now, PeruDateTime};

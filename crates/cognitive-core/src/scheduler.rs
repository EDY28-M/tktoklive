//! Adaptive pacing and the guards that keep an autonomous live show sane.
//!
//! The scheduler decides **when** the model is asked again, how long Valentina should stay quiet, when a commercial
//! mention has cooled down, and when the system must override a decision (rate limits, token budget, too many
//! consecutive interventions). It never decides *what* she says.
//!
//! Delays are deterministic functions of the context (chat activity, pending questions, consecutive interventions,
//! time since the last turn) instead of random numbers, so behaviour is reproducible and testable.

use crate::decision::{Capability, Decision, OfferIntent};
use crate::perception::{Importance, Perception};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Tunable pacing and safety limits (loaded from the environment by the orchestrator).
#[derive(Debug, Clone, PartialEq)]
pub struct SchedulerConfig {
    /// Shortest silence between two of Valentina's own turns while the chat is busy.
    pub idle_min: Duration,
    /// Longest silence between two of her own turns while nobody writes.
    pub idle_max: Duration,
    /// Silence after answering a viewer.
    pub idle_after_reply_min: Duration,
    /// Silence after answering a viewer when the chat went quiet again.
    pub idle_after_reply_max: Duration,
    /// Consecutive interventions allowed before the system forces a pause.
    pub max_consecutive: u32,
    /// Pause imposed when the consecutive cap is reached.
    pub cooldown_after_max: Duration,
    /// Minimum gap between the end of one turn and the start of the next.
    pub min_turn_gap: Duration,
    /// How long a commercial mention stays "cool".
    pub commercial_cooldown: Duration,
    /// Model evaluations allowed per rolling minute.
    pub llm_calls_per_min: u32,
    /// Minimum time between two model evaluations.
    pub llm_min_interval: Duration,
    /// Token budget per rolling hour.
    pub token_budget_per_hour: u64,
    /// How long to wait after the model decided to stay silent.
    pub silence_hold: Duration,
    /// Longest wait for a sentence boundary before cutting a monologue for an important question.
    pub interruption_max_wait: Duration,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            idle_min: Duration::from_secs(6),
            idle_max: Duration::from_secs(55),
            idle_after_reply_min: Duration::from_secs(4),
            idle_after_reply_max: Duration::from_secs(25),
            max_consecutive: 7,
            cooldown_after_max: Duration::from_secs(18),
            min_turn_gap: Duration::from_millis(150),
            commercial_cooldown: Duration::from_secs(240),
            llm_calls_per_min: 12,
            llm_min_interval: Duration::from_millis(1_500),
            token_budget_per_hour: 1_000_000,
            silence_hold: Duration::from_secs(9),
            interruption_max_wait: Duration::from_millis(2_500),
        }
    }
}

fn env_secs(key: &str, default: Duration) -> Duration {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|secs| secs.is_finite() && *secs > 0.0)
        .map_or(default, Duration::from_secs_f64)
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

impl SchedulerConfig {
    /// Reads the pacing configuration from the environment, falling back to tuned defaults.
    pub fn from_env() -> Self {
        let default = Self::default();
        Self {
            idle_min: env_secs("VALENTINA_IDLE_MIN_SECS", default.idle_min),
            idle_max: env_secs("VALENTINA_IDLE_MAX_SECS", default.idle_max),
            idle_after_reply_min: env_secs(
                "VALENTINA_REPLY_GAP_MIN_SECS",
                default.idle_after_reply_min,
            ),
            idle_after_reply_max: env_secs(
                "VALENTINA_REPLY_GAP_MAX_SECS",
                default.idle_after_reply_max,
            ),
            max_consecutive: env_u64(
                "VALENTINA_MAX_CONSECUTIVE",
                u64::from(default.max_consecutive),
            ) as u32,
            cooldown_after_max: env_secs(
                "VALENTINA_CONSECUTIVE_COOLDOWN_SECS",
                default.cooldown_after_max,
            ),
            min_turn_gap: env_secs("VALENTINA_TURN_GAP_SECS", default.min_turn_gap),
            commercial_cooldown: env_secs(
                "VALENTINA_COMMERCIAL_COOLDOWN_SECS",
                default.commercial_cooldown,
            ),
            llm_calls_per_min: env_u64(
                "VALENTINA_LLM_CALLS_PER_MIN",
                u64::from(default.llm_calls_per_min),
            ) as u32,
            llm_min_interval: env_secs("VALENTINA_LLM_MIN_INTERVAL_SECS", default.llm_min_interval),
            token_budget_per_hour: env_u64(
                "VALENTINA_TOKEN_BUDGET_HOUR",
                default.token_budget_per_hour,
            ),
            silence_hold: env_secs("VALENTINA_SILENCE_HOLD_SECS", default.silence_hold),
            interruption_max_wait: env_secs(
                "VALENTINA_INTERRUPT_MAX_WAIT_SECS",
                default.interruption_max_wait,
            ),
        }
    }
}

/// Which kind of pause should be scheduled after the current decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleKind {
    /// After one of Valentina's own monologues.
    AfterMonologue,
    /// After answering a viewer.
    AfterReply,
    /// After she decided to stay silent.
    AfterSilence,
}

/// Result of validating a decision against the pacing and safety guards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// The decision may be executed.
    Speak,
    /// The decision produces no speech; the string says why.
    Silence(String),
    /// No model call is allowed right now; retry later.
    RateLimited(String),
}

/// Live counters shown on the dashboard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchedulerSnapshot {
    pub decisions: u64,
    pub silences: u64,
    pub forced_silences: u64,
    pub consecutive_interventions: u32,
    pub calls_last_minute: u32,
    pub calls_limit_per_minute: u32,
    pub tokens_last_hour: u64,
    pub token_limit_per_hour: u64,
    /// Seconds until the hourly token budget resets (0 while it is not exhausted).
    #[serde(default)]
    pub token_reset_in_secs: u64,
    pub next_evaluation_ms: u64,
    pub commercial_cooldown_remaining_secs: u64,
    pub repetitions: u32,
    pub invalidated_prepared: u64,
    pub min_turn_gap_ms: u64,
}

/// The pacing state machine of the cognitive loop.
#[derive(Debug)]
pub struct CognitiveScheduler {
    cfg: SchedulerConfig,
    last_decision_at: Option<Instant>,
    last_intervention_at: Option<Instant>,
    last_offer_at: Option<Instant>,
    last_turn_finished_at: Option<Instant>,
    consecutive: u32,
    calls: VecDeque<Instant>,
    tokens_window_start: Option<Instant>,
    tokens_used: u64,
    next_evaluation: Instant,
    decisions: u64,
    silences: u64,
    forced_silences: u64,
    repetitions: u32,
    invalidated_prepared: u64,
    /// Consecutive decisions where she stayed silent (drives the silent backoff and the LLM budget).
    silences_in_a_row: u32,
}

impl CognitiveScheduler {
    pub fn new(cfg: SchedulerConfig, now: Instant) -> Self {
        Self {
            cfg,
            last_decision_at: None,
            last_intervention_at: None,
            last_offer_at: None,
            last_turn_finished_at: None,
            consecutive: 0,
            calls: VecDeque::new(),
            tokens_window_start: None,
            tokens_used: 0,
            next_evaluation: now,
            decisions: 0,
            silences: 0,
            forced_silences: 0,
            repetitions: 0,
            invalidated_prepared: 0,
            silences_in_a_row: 0,
        }
    }

    pub fn config(&self) -> &SchedulerConfig {
        &self.cfg
    }

    /// Replaces the pacing configuration live (operator settings page). Timers already scheduled keep their instant;
    /// the next decision uses the new values.
    pub fn set_config(&mut self, cfg: SchedulerConfig) {
        self.cfg = cfg;
    }

    pub fn consecutive_interventions(&self) -> u32 {
        self.consecutive
    }

    pub fn next_evaluation(&self) -> Instant {
        self.next_evaluation
    }

    pub fn set_next_evaluation(&mut self, at: Instant) {
        self.next_evaluation = at;
    }

    pub fn last_intervention_at(&self) -> Option<Instant> {
        self.last_intervention_at
    }

    /// Registers that a model evaluation started (counts against the rolling per-minute limit).
    pub fn note_llm_call(&mut self, now: Instant) {
        self.calls.push_back(now);
        self.trim_calls(now);
    }

    fn trim_calls(&mut self, now: Instant) {
        let window = Duration::from_secs(60);
        while let Some(front) = self.calls.front() {
            if now.saturating_duration_since(*front) > window {
                self.calls.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn calls_last_minute(&mut self, now: Instant) -> usize {
        self.trim_calls(now);
        self.calls.len()
    }

    /// Whether a model evaluation is allowed right now.
    pub fn llm_allowed(&mut self, now: Instant) -> bool {
        if self.calls_last_minute(now) >= self.cfg.llm_calls_per_min as usize {
            return false;
        }
        match self.last_decision_at {
            Some(last) => now.saturating_duration_since(last) >= self.cfg.llm_min_interval,
            None => true,
        }
    }

    /// Registers token usage reported by the provider.
    pub fn note_tokens(&mut self, now: Instant, tokens: u64) {
        match self.tokens_window_start {
            Some(start) if now.saturating_duration_since(start) < Duration::from_secs(3_600) => {}
            _ => {
                self.tokens_window_start = Some(now);
                self.tokens_used = 0;
            }
        }
        self.tokens_used = self.tokens_used.saturating_add(tokens);
    }

    /// Time until the hourly token window resets, only while the budget is exhausted.
    pub fn tokens_reset_in(&self, now: Instant) -> Option<Duration> {
        if !self.tokens_exhausted(now) {
            return None;
        }
        self.tokens_window_start
            .map(|start| (start + Duration::from_secs(3_600)).saturating_duration_since(now))
    }

    pub fn tokens_exhausted(&self, now: Instant) -> bool {
        match self.tokens_window_start {
            Some(start) if now.saturating_duration_since(start) < Duration::from_secs(3_600) => {
                self.tokens_used >= self.cfg.token_budget_per_hour
            }
            _ => false,
        }
    }

    pub fn tokens_last_hour(&mut self, now: Instant) -> u64 {
        if let Some(start) = self.tokens_window_start {
            if now.saturating_duration_since(start) >= Duration::from_secs(3_600) {
                self.tokens_window_start = Some(now);
                self.tokens_used = 0;
            }
        }
        self.tokens_used
    }

    /// Whether a commercial mention is allowed (an explicit price/trial question always is).
    pub fn commercial_ready(&self, now: Instant, urgent: bool) -> bool {
        if urgent {
            return true;
        }
        match self.last_offer_at {
            Some(last) => now.saturating_duration_since(last) >= self.cfg.commercial_cooldown,
            None => true,
        }
    }

    pub fn commercial_cooldown_remaining(&self, now: Instant) -> Duration {
        match self.last_offer_at {
            Some(last) => {
                let elapsed = now.saturating_duration_since(last);
                self.cfg.commercial_cooldown.saturating_sub(elapsed)
            }
            None => Duration::ZERO,
        }
    }

    pub fn note_offer(&mut self, now: Instant) {
        self.last_offer_at = Some(now);
    }

    pub fn note_turn_finished(&mut self, now: Instant) {
        self.last_turn_finished_at = Some(now);
        self.last_intervention_at = Some(now);
    }

    pub fn last_turn_finished_at(&self) -> Option<Instant> {
        self.last_turn_finished_at
    }

    pub fn note_repetition(&mut self) {
        self.repetitions = self.repetitions.saturating_add(1);
    }

    pub fn note_prepared_invalidated(&mut self) {
        self.invalidated_prepared = self.invalidated_prepared.saturating_add(1);
    }

    /// A quiet moment to leave before the next decision, based on the live context.
    pub fn idle_delay(&self, perception: &Perception, kind: IdleKind) -> Duration {
        let cfg = &self.cfg;
        if kind == IdleKind::AfterSilence {
            if !perception.pending_comments.is_empty() {
                return cfg.idle_after_reply_min;
            }
            // Silent backoff: a model that keeps choosing silence must not burn a request every few seconds.
            let factor = 1_u32 << self.silences_in_a_row.saturating_sub(1).min(3);
            return (cfg.silence_hold * factor).min(Duration::from_secs(60));
        }
        let (min, max) = match kind {
            IdleKind::AfterReply => (cfg.idle_after_reply_min, cfg.idle_after_reply_max),
            _ => (cfg.idle_min, cfg.idle_max),
        };
        let min_ms = min.as_millis().max(1) as u64;
        match perception.demo_step {
            // The receipt waits a while for a viewer to type an e-mail (a comment wakes her up earlier).
            Some(crate::demo_flow::SaleStep::AwaitEmail) => {
                return Duration::from_secs(20).max(cfg.idle_after_reply_min);
            }
            // A sale in progress on screen: the next step follows after a short pause, not after a quiet stretch.
            Some(_) => return cfg.idle_after_reply_min,
            None if perception.tour_next.is_some() => return cfg.idle_after_reply_min,
            None if perception.session_next => return cfg.idle_after_reply_min,
            None if perception.company_next.is_some() => return cfg.idle_after_reply_min,
            None if perception.users_next.is_some() => return cfg.idle_after_reply_min,
            None => {}
        }
        if !perception.pending_comments.is_empty() {
            // somebody is waiting for an answer: decide as soon as the turn gap allows
            return min;
        }
        let max_ms = max.as_millis().max(u128::from(min_ms)) as u64;
        let span = max_ms - min_ms;
        let activity = perception.comments_last_3min.min(6) as u64;
        let quiet_factor = if activity == 0 {
            1.0
        } else {
            (6 - activity) as f64 / 6.0
        };
        let mut ms = min_ms + (span as f64 * quiet_factor) as u64;
        if self.consecutive >= cfg.max_consecutive {
            return cfg.cooldown_after_max;
        }
        if self.consecutive > 1 {
            let fatigue = (1.0 + (f64::from(self.consecutive) - 1.0) * 0.35).min(2.6);
            ms = (ms as f64 * fatigue) as u64;
        }
        if perception.comments_last_3min == 0 {
            if let Some(secs) = perception.secs_since_last_turn {
                if secs > 240 {
                    ms = (ms as f64 * 1.5) as u64;
                }
                if secs > 600 {
                    ms = (ms as f64 * 2.0) as u64;
                }
            }
        }
        let ceiling = max_ms.saturating_mul(2).max(min_ms);
        Duration::from_millis(ms.clamp(min_ms, ceiling))
    }

    /// Applies the commercial cooldown and the consecutive-intervention cap to a decision.
    pub fn admit(
        &mut self,
        now: Instant,
        decision: &mut Decision,
        perception: &Perception,
    ) -> Admission {
        if self.tokens_exhausted(now) {
            return Admission::RateLimited("presupuesto de tokens por hora agotado".into());
        }
        if !self.llm_allowed(now) {
            return Admission::RateLimited("límite de evaluaciones por minuto alcanzado".into());
        }
        if decision.offer.is_offer()
            && !self.commercial_ready(now, perception.commercial_question_pending)
        {
            let before = decision.offer;
            decision.offer = OfferIntent::None;
            decision.warnings.push(format!(
                "oferta {} retirada: enfriamiento comercial activo",
                before.code()
            ));
            if decision.reason.is_none() {
                decision.reason =
                    Some("enfriamiento comercial: se mantiene la conversación sin oferta".into());
            }
        }
        if !decision.is_intervention() {
            return Admission::Silence(
                decision
                    .reason
                    .clone()
                    .unwrap_or_else(|| "la modelo decidió no intervenir".into()),
            );
        }
        let audience_engaged = perception
            .new_comments
            .iter()
            .chain(perception.pending_comments.iter())
            .any(|comment| comment.importance == Importance::Critical);
        // A sale shown step by step is one demonstration, not a string of unanswered interventions.
        if self.consecutive >= self.cfg.max_consecutive
            && !audience_engaged
            && !perception.guided_demo()
        {
            decision.speak = false;
            decision.capability = Capability::Silence;
            decision.intent = "silence".to_string();
            decision.reason =
                Some("tope de intervenciones consecutivas: el chat necesita espacio".into());
            self.forced_silences = self.forced_silences.saturating_add(1);
            return Admission::Silence("tope de intervenciones consecutivas".into());
        }
        Admission::Speak
    }

    /// Records the outcome of a decision and returns the delay to schedule next.
    pub fn note_decision(
        &mut self,
        now: Instant,
        decision: &Decision,
        perception: &Perception,
    ) -> Duration {
        self.decisions = self.decisions.saturating_add(1);
        self.last_decision_at = Some(now);
        let (kind, delay) = if decision.is_intervention() {
            self.silences_in_a_row = 0;
            self.consecutive = self.consecutive.saturating_add(1);
            self.last_intervention_at = Some(now);
            if decision.offer.is_offer() {
                self.note_offer(now);
            }
            let kind = match decision.capability {
                Capability::Reply | Capability::GroupReplies | Capability::AcknowledgeError => {
                    IdleKind::AfterReply
                }
                _ => IdleKind::AfterMonologue,
            };
            (kind, self.idle_delay(perception, kind))
        } else {
            self.silences = self.silences.saturating_add(1);
            self.silences_in_a_row = self.silences_in_a_row.saturating_add(1);
            self.consecutive = 0;
            (
                IdleKind::AfterSilence,
                self.idle_delay(perception, IdleKind::AfterSilence),
            )
        };
        let _ = kind;
        self.next_evaluation = now + delay;
        delay
    }

    /// Dashboard snapshot.
    pub fn snapshot(&mut self, now: Instant) -> SchedulerSnapshot {
        let calls = self.calls_last_minute(now) as u32;
        SchedulerSnapshot {
            decisions: self.decisions,
            silences: self.silences,
            forced_silences: self.forced_silences,
            consecutive_interventions: self.consecutive,
            calls_last_minute: calls,
            calls_limit_per_minute: self.cfg.llm_calls_per_min,
            tokens_last_hour: self.tokens_last_hour(now),
            token_limit_per_hour: self.cfg.token_budget_per_hour,
            token_reset_in_secs: self.tokens_reset_in(now).map_or(0, |left| left.as_secs()),
            next_evaluation_ms: self
                .next_evaluation
                .saturating_duration_since(now)
                .as_millis() as u64,
            commercial_cooldown_remaining_secs: self.commercial_cooldown_remaining(now).as_secs(),
            repetitions: self.repetitions,
            invalidated_prepared: self.invalidated_prepared,
            min_turn_gap_ms: self.cfg.min_turn_gap.as_millis() as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::{DecisionSource, Mood};
    use crate::perception::{CommentView, Trigger};

    fn perception(comments: u32, pending: usize, secs_since_turn: Option<u64>) -> Perception {
        let comment = |index: u32, critical: bool| CommentView {
            author: format!("u{index}"),
            text: "¿tiene kardex?".into(),
            age_secs: 2,
            importance: if critical {
                Importance::Critical
            } else {
                Importance::Normal
            },
            commercial: false,
        };
        Perception {
            now_unix: 1_796_020_000,
            live_started_unix: 1_796_000_000,
            live_elapsed_secs: 20_000,
            trigger: Trigger::IdleTimer,
            mode: "automatic".into(),
            recent_comments: (0..comments).map(|i| comment(i, true)).collect(),
            new_comments: Vec::new(),
            pending_comments: (0..pending).map(|i| comment(i as u32 + 10, true)).collect(),
            comments_last_3min: comments,
            users_last_3min: comments,
            secs_since_last_turn: secs_since_turn,
            last_turn_excerpt: None,
            last_turn_words: 0,
            last_turn_capability: None,
            consecutive_interventions: 0,
            current_topic: None,
            recent_topics: vec![],
            recently_explained: vec![],
            current_module: None,
            current_route: None,
            current_screen: None,
            screen_siblings: vec![],
            secs_on_screen: None,
            demo_step: None,
            tour_next: None,
            session_next: false,
            company_next: None,
            users_next: None,
            screen_facts: vec![],
            recent_routes: Vec::new(),
            pending_routes: Vec::new(),
            modules_shown: 0,
            modules_total: 0,
            opening_guidance: None,
            current_scene: None,
            secs_since_last_offer: None,
            commercial_cooldown_secs: 240,
            commercial_question_pending: false,
            speaking: false,
            speaking_is_useful: false,
            known_viewers: vec![],
            viewer_count: None,
            likes: None,
            recent_gift: None,
            followers: None,
            follower_names: Vec::new(),
            viewer_names: Vec::new(),
            live_activity: Vec::new(),
            ai_provider: "test".into(),
        }
    }

    fn spoken_decision() -> Decision {
        decision(Capability::Continue, OfferIntent::None)
    }

    fn decision(capability: Capability, offer: OfferIntent) -> Decision {
        Decision {
            capability,
            intent: capability.code().into(),
            speak: true,
            topic: Some("inventario".into()),
            mood: Some(Mood::Carismatica),
            energy: 0.7,
            module: None,
            route: None,
            action: None,
            scene: None,
            sales_stage: None,
            offer,
            reply_to: vec![],
            note: None,
            source: DecisionSource::Model,
            reason: None,
            warnings: vec![],
        }
    }

    #[test]
    fn idle_delay_shrinks_with_chat_activity_and_pending_questions() {
        let now = Instant::now();
        let scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let hot = scheduler.idle_delay(&perception(6, 0, Some(5)), IdleKind::AfterMonologue);
        let warm = scheduler.idle_delay(&perception(2, 0, Some(5)), IdleKind::AfterMonologue);
        let quiet = scheduler.idle_delay(&perception(0, 0, Some(5)), IdleKind::AfterMonologue);
        let stale = scheduler.idle_delay(&perception(0, 0, Some(700)), IdleKind::AfterMonologue);
        assert!(hot <= warm, "hot {hot:?} should not exceed warm {warm:?}");
        assert!(
            warm < quiet,
            "warm {warm:?} should be shorter than quiet {quiet:?}"
        );
        assert!(
            quiet < stale,
            "quiet {quiet:?} should be shorter than stale {stale:?}"
        );
        let with_pending =
            scheduler.idle_delay(&perception(0, 2, Some(700)), IdleKind::AfterMonologue);
        assert_eq!(with_pending, SchedulerConfig::default().idle_min);
    }

    #[test]
    fn an_exhausted_token_budget_says_when_it_resets() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        assert_eq!(scheduler.tokens_reset_in(now), None);
        scheduler.note_tokens(now, SchedulerConfig::default().token_budget_per_hour);
        let later = now + Duration::from_secs(600);
        assert_eq!(
            scheduler.tokens_reset_in(later),
            Some(Duration::from_secs(3_000))
        );
        assert_eq!(scheduler.snapshot(later).token_reset_in_secs, 3_000);
        assert_eq!(
            scheduler.tokens_reset_in(now + Duration::from_secs(3_601)),
            None
        );
    }

    #[test]
    fn a_sale_in_progress_moves_on_quickly_and_past_the_consecutive_cap() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let mut selling = perception(0, 0, Some(700));
        selling.demo_step = Some(crate::demo_flow::SaleStep::Charge);
        let delay = scheduler.idle_delay(&selling, IdleKind::AfterMonologue);
        assert_eq!(delay, SchedulerConfig::default().idle_after_reply_min);
        scheduler.consecutive = SchedulerConfig::default().max_consecutive;
        let mut candidate = decision(Capability::ShowFeature, OfferIntent::None);
        assert_eq!(
            scheduler.admit(now, &mut candidate, &selling),
            Admission::Speak
        );
        let mut idle = decision(Capability::ShowFeature, OfferIntent::None);
        assert!(matches!(
            scheduler.admit(now, &mut idle, &perception(0, 0, Some(700))),
            Admission::Silence(_)
        ));
    }

    #[test]
    fn enforces_the_consecutive_intervention_cap_but_lets_real_questions_in() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let mut guard = decision(Capability::Continue, OfferIntent::None);
        for index in 0..SchedulerConfig::default().max_consecutive {
            scheduler.consecutive = index + 1;
            let mut candidate = guard.clone();
            let admission = scheduler.admit(now, &mut candidate, &perception(0, 0, Some(10)));
            if index + 1 < SchedulerConfig::default().max_consecutive {
                assert_eq!(admission, Admission::Speak);
            } else {
                assert!(
                    matches!(admission, Admission::Silence(_)),
                    "cap must force silence"
                );
                assert!(!candidate.speak);
            }
        }
        scheduler.consecutive = 99;
        let mut question = perception(0, 0, Some(10));
        question.pending_comments.push(CommentView {
            author: "Rosa".into(),
            text: "¿cuánto cuesta?".into(),
            age_secs: 3,
            importance: Importance::Critical,
            commercial: true,
        });
        question.commercial_question_pending = true;
        assert_eq!(
            scheduler.admit(now, &mut guard, &question),
            Admission::Speak
        );
    }

    #[test]
    fn applies_the_commercial_cooldown_unless_the_viewer_asked_about_price() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        scheduler.note_offer(now);
        let mut offer = decision(Capability::Offer, OfferIntent::Direct);
        let admission = scheduler.admit(
            now + Duration::from_secs(10),
            &mut offer,
            &perception(1, 0, None),
        );
        assert_eq!(admission, Admission::Speak);
        assert_eq!(
            offer.offer,
            OfferIntent::None,
            "cooldown must strip the offer"
        );
        assert!(offer.warnings.iter().any(|w| w.contains("enfriamiento")));

        let mut urgent = decision(Capability::Offer, OfferIntent::Direct);
        let mut question = perception(1, 0, None);
        question.commercial_question_pending = true;
        assert_eq!(
            scheduler.admit(now + Duration::from_secs(10), &mut urgent, &question),
            Admission::Speak
        );
        assert_eq!(
            urgent.offer,
            OfferIntent::Direct,
            "an explicit price question bypasses the cooldown"
        );
    }

    #[test]
    fn rate_limits_evaluations_and_token_budget() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let calls = SchedulerConfig::default().llm_calls_per_min;
        for index in 0..calls {
            scheduler.note_llm_call(now + Duration::from_millis(u64::from(index) * 4));
        }
        assert!(!scheduler.llm_allowed(now + Duration::from_secs(3)));
        let earlier = scheduler.calls_last_minute(now + Duration::from_secs(3));
        assert_eq!(earlier as u32, calls);
        assert!(scheduler.llm_allowed(now + Duration::from_secs(61)));

        scheduler.note_tokens(now, SchedulerConfig::default().token_budget_per_hour + 1);
        assert!(scheduler.tokens_exhausted(now));
        let mut candidate = decision(Capability::Explain, OfferIntent::None);
        assert!(matches!(
            scheduler.admit(now, &mut candidate, &perception(1, 0, None)),
            Admission::RateLimited(_)
        ));
        // the rolling window resets after an hour
        assert!(!scheduler.tokens_exhausted(now + Duration::from_secs(3_601)));
    }

    #[test]
    fn silence_resets_the_consecutive_counter_and_schedules_a_hold() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let spoken = decision(Capability::Reflect, OfferIntent::None);
        let delay = scheduler.note_decision(now, &spoken, &perception(2, 0, Some(5)));
        assert!(delay >= SchedulerConfig::default().idle_min);
        assert_eq!(scheduler.consecutive_interventions(), 1);
        let silence = Decision::silence(DecisionSource::Model, "nada útil que decir");
        scheduler.note_decision(
            now + Duration::from_secs(1),
            &silence,
            &perception(2, 0, Some(6)),
        );
        assert_eq!(scheduler.consecutive_interventions(), 0);
        let snapshot = scheduler.snapshot(now + Duration::from_secs(2));
        assert_eq!(snapshot.decisions, 2);
        assert_eq!(snapshot.silences, 1);
    }

    #[test]
    fn silent_backoff_grows_and_caps_while_the_chat_is_empty() {
        let now = Instant::now();
        let mut scheduler = CognitiveScheduler::new(SchedulerConfig::default(), now);
        let quiet = perception(0, 0, Some(30));
        let silence = Decision::silence(DecisionSource::Model, "nada útil que decir");
        let mut delays = Vec::new();
        let mut at = now;
        for _ in 0..5 {
            at += Duration::from_secs(1);
            delays.push(scheduler.note_decision(at, &silence, &quiet).as_secs());
        }
        assert!(delays[0] >= 9, "{delays:?}");
        assert!(delays[1] > delays[0], "the backoff must grow: {delays:?}");
        assert!(delays[4] <= 60, "the backoff must cap: {delays:?}");
        // speaking again resets the backoff
        let spoken = spoken_decision();
        let _ = scheduler.note_decision(at, &spoken, &perception(6, 0, Some(1)));
        at += Duration::from_secs(1);
        let reset = scheduler.note_decision(at, &silence, &quiet).as_secs();
        assert_eq!(reset, delays[0], "a spoken turn resets the silent backoff");
    }

    #[test]
    fn operator_and_explicit_limits_are_read_from_the_environment() {
        // Defaults must remain stable even with an empty environment.
        let config = SchedulerConfig::from_env();
        assert!(config.idle_min < config.idle_max);
        assert!(config.commercial_cooldown >= Duration::from_secs(60));
        assert!(config.max_consecutive >= 3);
    }
}

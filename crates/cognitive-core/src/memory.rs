//! Hybrid memory for the live show: immediate, episodic, per-viewer, semantic and continuity.
//!
//! The old director sent the last 12 exchanges to the model on every request. That is replaced by a small, bounded
//! store that (a) keeps the live short-term thread, (b) records the episodes of the transmission, (c) remembers what
//! each public username talked about, (d) holds continuity threads/examples that must not repeat, and (e) can recall
//! verified semantic facts. Only what is relevant for the current decision is rendered into the prompt.
//!
//! Persistence is the simplest mechanism that fits this workspace: one bounded JSON snapshot written atomically to
//! `.valentina/memory.json`. No database, no vector index, no new dependency. Public usernames and short excerpts of
//! public chat are the only personal data stored; comments are truncated and never persisted with metadata beyond the
//! public name, interests and timestamps.

use crate::perception::{sanitize_untrusted, Perception};
use crate::prompt::verified_facts;
use crate::timeutil::duration_es;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

pub const MAX_IMMEDIATE: usize = 24;
pub const MAX_EPISODES: usize = 120;
pub const MAX_USERS: usize = 60;
pub const MAX_TOPICS: usize = 40;
pub const MAX_PENDING: usize = 8;
pub const MAX_EXAMPLES: usize = 20;
pub const MAX_OFFERS: usize = 12;
pub const MAX_CORRECTIONS: usize = 12;
pub const MAX_COMMENT_CHARS: usize = 240;
pub const MAX_EXCERPT_CHARS: usize = 200;
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum characters of rendered memory context for one decision.
pub const MAX_CONTEXT_CHARS: usize = 1_400;

/// Who produced an exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Valentina,
}

/// One recent exchange (immediate memory).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exchange {
    pub unix: u64,
    pub role: Role,
    pub author: Option<String>,
    pub text: String,
    pub topic: Option<String>,
}

/// Kind of episodic event worth remembering after the live finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeKind {
    QuestionAnswered,
    TopicIntroduced,
    FeatureShown,
    OfferMentioned,
    Correction,
    Silence,
}

/// One important event of the transmission (episodic memory).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    pub unix: u64,
    pub kind: EpisodeKind,
    pub topic: String,
    pub summary: String,
}

/// What is known about one public viewer name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UserProfile {
    pub name: String,
    pub first_seen: u64,
    pub last_seen: u64,
    pub turns: u32,
    pub interests: Vec<String>,
    pub business: Option<String>,
    pub last_questions: VecDeque<String>,
    pub corrections: u32,
}

/// Away-from-topic thread that should be picked up again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingThread {
    pub topic: String,
    pub unix: u64,
    pub reason: String,
    pub viewer: Option<String>,
}

/// Example already used in the live (avoid repeating it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExampleUse {
    pub unix: u64,
    pub text: String,
}

/// A correction Valentina made (so she does not flip back).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub unix: u64,
    pub wrong: String,
    pub right: String,
}

/// The whole persisted memory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub created_unix: u64,
    pub updated_unix: u64,
    pub turns: u64,
    pub immediate: VecDeque<Exchange>,
    pub episodes: VecDeque<Episode>,
    pub users: BTreeMap<String, UserProfile>,
    pub topics: VecDeque<(u64, String)>,
    pub pending: VecDeque<PendingThread>,
    pub used_examples: VecDeque<ExampleUse>,
    pub offers: VecDeque<u64>,
    pub corrections: VecDeque<Correction>,
    pub semantic_uses: VecDeque<String>,
}

/// Memory loaded from disk plus the path used to persist it.
#[derive(Debug)]
pub struct MemoryStore {
    path: Option<PathBuf>,
    memory: Memory,
    dirty: bool,
    load_warning: Option<String>,
}

impl MemoryStore {
    /// Builds an empty in-memory store (tests, rules-only mode).
    pub fn in_memory() -> Self {
        Self {
            path: None,
            memory: Memory::default(),
            dirty: false,
            load_warning: None,
        }
    }

    /// Loads the snapshot at `path` (starting empty when missing or unreadable).
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut store = Self {
            path: Some(path.clone()),
            memory: Memory::default(),
            dirty: false,
            load_warning: None,
        };
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_FILE_BYTES => {
                store.load_warning = Some(format!(
                    "memoria en {} excede {} bytes; se ignora",
                    path.display(),
                    MAX_FILE_BYTES
                ));
            }
            Ok(_) => match std::fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<Memory>(&raw) {
                    Ok(memory) => {
                        store.memory = memory;
                        store.memory.trim();
                    }
                    Err(err) => {
                        store.load_warning =
                            Some(format!("memoria ilegible en {}: {err}", path.display()))
                    }
                },
                Err(err) => {
                    store.load_warning = Some(format!("no se pudo leer {}: {err}", path.display()))
                }
            },
            Err(_) => { /* first run: no snapshot yet */ }
        }
        if store.memory.created_unix == 0 {
            store.memory.created_unix = crate::timeutil::unix_now();
        }
        store
    }

    pub fn load_warning(&self) -> Option<&str> {
        self.load_warning.as_deref()
    }

    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    pub fn memory_mut(&mut self) -> &mut Memory {
        self.dirty = true;
        &mut self.memory
    }

    /// Persists the snapshot with a temp-file + rename (atomic on the same filesystem).
    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some(path) = self.path.clone() else {
            self.dirty = false;
            return Ok(());
        };
        self.memory.trim();
        self.memory.updated_unix = crate::timeutil::unix_now();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string(&self.memory).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        self.dirty = false;
        Ok(())
    }
}

impl Memory {
    /// Trims every collection back inside its bound.
    pub fn trim(&mut self) {
        while self.immediate.len() > MAX_IMMEDIATE {
            self.immediate.pop_front();
        }
        while self.episodes.len() > MAX_EPISODES {
            self.episodes.pop_front();
        }
        while self.topics.len() > MAX_TOPICS {
            self.topics.pop_front();
        }
        while self.pending.len() > MAX_PENDING {
            self.pending.pop_front();
        }
        while self.used_examples.len() > MAX_EXAMPLES {
            self.used_examples.pop_front();
        }
        while self.offers.len() > MAX_OFFERS {
            self.offers.pop_front();
        }
        while self.corrections.len() > MAX_CORRECTIONS {
            self.corrections.pop_front();
        }
        while self.semantic_uses.len() > 24 {
            self.semantic_uses.pop_front();
        }
        while self.users.len() > MAX_USERS {
            let victim = self
                .users
                .iter()
                .min_by_key(|(_, profile)| profile.last_seen)
                .map(|(name, _)| name.clone());
            match victim {
                Some(name) => {
                    self.users.remove(&name);
                }
                None => break,
            }
        }
        for profile in self.users.values_mut() {
            while profile.last_questions.len() > 4 {
                profile.last_questions.pop_front();
            }
            profile.interests.truncate(5);
        }
    }

    /// Total number of stored items (dashboard/telemetry).
    pub fn item_count(&self) -> usize {
        self.immediate.len()
            + self.episodes.len()
            + self.users.len()
            + self.pending.len()
            + self.used_examples.len()
            + self.corrections.len()
    }

    /// Records a viewer comment in the immediate memory and updates the viewer profile.
    pub fn observe_comment(&mut self, unix: u64, author: &str, text: &str, topic: Option<&str>) {
        let clean_text = sanitize_untrusted(text, MAX_COMMENT_CHARS);
        if clean_text.is_empty() {
            return;
        }
        let author = sanitize_untrusted(author, 32);
        let author = if author.is_empty() {
            "Espectador".to_string()
        } else {
            author
        };
        self.immediate.push_back(Exchange {
            unix,
            role: Role::Viewer,
            author: Some(author.clone()),
            text: clean_text.clone(),
            topic: topic.map(str::to_string),
        });
        let profile = self
            .users
            .entry(author.clone())
            .or_insert_with(|| UserProfile {
                name: author.clone(),
                first_seen: unix,
                ..Default::default()
            });
        profile.last_seen = unix;
        profile.turns += 1;
        for interest in extract_interests(&clean_text) {
            if !profile.interests.contains(&interest) {
                profile.interests.push(interest);
            }
        }
        if let Some(business) = extract_business(&clean_text) {
            profile.business = Some(business);
        }
        if clean_text.contains('?') || clean_text.contains('¿') {
            profile
                .last_questions
                .push_back(clean_text.chars().take(140).collect());
        }
        self.trim();
    }

    /// Records one spoken intervention of Valentina.
    pub fn record_intervention(
        &mut self,
        unix: u64,
        text: &str,
        topic: Option<&str>,
        offer: bool,
        example: Option<&str>,
    ) {
        let clean = sanitize_untrusted(text, MAX_EXCERPT_CHARS);
        self.immediate.push_back(Exchange {
            unix,
            role: Role::Valentina,
            author: None,
            text: clean.clone(),
            topic: topic.map(str::to_string),
        });
        self.turns += 1;
        if let Some(topic) = topic {
            self.topics.push_back((unix, topic.to_string()));
        }
        if offer {
            self.offers.push_back(unix);
        }
        if let Some(example) = example {
            let example = sanitize_untrusted(example, 120);
            if !example.is_empty() {
                self.used_examples.push_back(ExampleUse {
                    unix,
                    text: example,
                });
            }
        }
        self.trim();
    }

    /// Records an episodic event.
    pub fn record_episode(&mut self, unix: u64, kind: EpisodeKind, topic: &str, summary: &str) {
        self.episodes.push_back(Episode {
            unix,
            kind,
            topic: sanitize_untrusted(topic, 48),
            summary: sanitize_untrusted(summary, MAX_EXCERPT_CHARS),
        });
        self.trim();
    }

    /// Registers a thread to pick up later.
    pub fn note_pending(&mut self, unix: u64, topic: &str, reason: &str, viewer: Option<&str>) {
        let topic = sanitize_untrusted(topic, 48);
        if topic.is_empty() {
            return;
        }
        if self
            .pending
            .iter()
            .any(|p| p.topic.eq_ignore_ascii_case(&topic))
        {
            return;
        }
        self.pending.push_back(PendingThread {
            topic,
            unix,
            reason: sanitize_untrusted(reason, 120),
            viewer: viewer.map(|v| sanitize_untrusted(v, 24)),
        });
        self.trim();
    }

    /// Removes a pending thread once it was picked up.
    pub fn resolve_pending(&mut self, topic: &str) {
        self.pending
            .retain(|p| !p.topic.eq_ignore_ascii_case(topic));
    }

    /// Registers a correction so Valentina does not flip back to the wrong answer.
    pub fn record_correction(&mut self, unix: u64, wrong: &str, right: &str) {
        self.corrections.push_back(Correction {
            unix,
            wrong: sanitize_untrusted(wrong, 120),
            right: sanitize_untrusted(right, 120),
        });
        self.trim();
    }

    /// Registers a verified fact that was used (avoid repeating the same fact every turn).
    /// Once every fact was used the cycle restarts, so long broadcasts never run out of details.
    pub fn record_semantic_use(&mut self, fact_id: &str) {
        if self.semantic_uses.len() >= crate::prompt::VERIFIED_FACTS.len() {
            self.semantic_uses.clear();
        }
        if !self.semantic_uses.iter().any(|f| f == fact_id) {
            self.semantic_uses.push_back(fact_id.to_string());
            self.trim();
        }
    }

    /// Most recent offer timestamp.
    pub fn last_offer(&self) -> Option<u64> {
        self.offers.back().copied()
    }

    /// Short summaries of what was explained in the last few minutes (anti-repetition signal).
    pub fn recent_episode_summaries(
        &self,
        now: u64,
        window_secs: u64,
        limit: usize,
    ) -> Vec<String> {
        self.episodes
            .iter()
            .rev()
            .filter(|episode| now.saturating_sub(episode.unix) <= window_secs)
            .take(limit)
            .map(|episode| {
                let summary: String = episode.summary.chars().take(80).collect();
                format!("{}: {}", episode.topic, summary)
            })
            .collect()
    }

    /// Renders the short recent-conversation block (immediate memory) for the prompt.
    pub fn render_immediate(&self, max_exchanges: usize) -> String {
        let mut out = String::new();
        for exchange in self.immediate.iter().rev().take(max_exchanges).rev() {
            match exchange.role {
                Role::Viewer => out.push_str(&format!(
                    "- {}: «{}»\n",
                    exchange.author.as_deref().unwrap_or("Espectador"),
                    exchange.text
                )),
                Role::Valentina => out.push_str(&format!("- Valentina: «{}»\n", exchange.text)),
            }
        }
        out
    }

    /// Selects the memory that matters for the current decision (nothing else is sent to the model).
    pub fn recall(&self, perception: &Perception) -> MemoryContext {
        let now = perception.now_unix;
        let mut query = String::new();
        for comment in perception
            .new_comments
            .iter()
            .chain(perception.pending_comments.iter())
        {
            query.push(' ');
            query.push_str(&comment.text.to_lowercase());
        }
        if let Some(topic) = &perception.current_topic {
            query.push(' ');
            query.push_str(&topic.to_lowercase());
        }
        let query_tokens = tokenize(&query);

        let mut users: Vec<(i32, &UserProfile)> = Vec::new();
        let recent_names: Vec<String> = perception
            .new_comments
            .iter()
            .chain(perception.recent_comments.iter())
            .map(|c| c.author.to_lowercase())
            .collect();
        for profile in self.users.values() {
            let mut score = 0;
            if recent_names.contains(&profile.name.to_lowercase()) {
                score += 4;
            }
            if let Some(comment) = perception
                .new_comments
                .iter()
                .find(|c| c.author.eq_ignore_ascii_case(&profile.name))
            {
                score += 2 + (profile.turns.min(6) as i32);
                if comment.commercial {
                    score += 1;
                }
            }
            let recency = now.saturating_sub(profile.last_seen);
            if recency < 900 {
                score += 2;
            } else if recency < 3_600 {
                score += 1;
            } else {
                score -= 1;
            }
            if score > 0 {
                users.push((score, profile));
            }
        }
        users.sort_by_key(|(score, profile)| (-*score, std::cmp::Reverse(profile.last_seen)));
        let users: Vec<ViewerMemory> = users
            .into_iter()
            .take(4)
            .map(|(_, profile)| ViewerMemory {
                name: profile.name.clone(),
                last_seen_secs: now.saturating_sub(profile.last_seen),
                turns: profile.turns,
                interests: profile.interests.clone(),
                business: profile.business.clone(),
                last_question: profile.last_questions.back().cloned(),
            })
            .collect();

        let mut episodes: Vec<(i32, &Episode)> = Vec::new();
        for episode in &self.episodes {
            let overlap = tokenize(&format!("{} {}", episode.topic, episode.summary))
                .iter()
                .filter(|token| query_tokens.contains(token))
                .count() as i32;
            let age = now.saturating_sub(episode.unix);
            let recency = if age < 600 {
                3
            } else if age < 1_800 {
                2
            } else if age < 4_800 {
                1
            } else {
                0
            };
            let score = overlap * 2 + recency;
            if score > 0 {
                episodes.push((score, episode));
            }
        }
        episodes.sort_by_key(|(score, episode)| (-*score, std::cmp::Reverse(episode.unix)));
        let episodes: Vec<EpisodeMemory> = episodes
            .into_iter()
            .take(3)
            .map(|(_, episode)| EpisodeMemory {
                ago_secs: now.saturating_sub(episode.unix),
                topic: episode.topic.clone(),
                summary: episode.summary.clone(),
                kind: episode.kind,
            })
            .collect();

        let pending: Vec<PendingMemory> = self
            .pending
            .iter()
            .rev()
            .take(3)
            .map(|thread| PendingMemory {
                topic: thread.topic.clone(),
                reason: thread.reason.clone(),
                viewer: thread.viewer.clone(),
                ago_secs: now.saturating_sub(thread.unix),
            })
            .collect();

        let examples: Vec<String> = self
            .used_examples
            .iter()
            .rev()
            .take(5)
            .map(|e| e.text.clone())
            .collect();

        let facts: Vec<FactMemory> = verified_facts(&query_tokens, &self.semantic_uses, 2)
            .into_iter()
            .map(|fact| FactMemory {
                id: fact.id,
                text: fact.text,
            })
            .collect();

        MemoryContext {
            users,
            episodes,
            pending,
            examples,
            facts,
            corrections: self
                .corrections
                .iter()
                .rev()
                .take(2)
                .map(|c| CorrectionMemory {
                    wrong: c.wrong.clone(),
                    right: c.right.clone(),
                })
                .collect(),
            last_offer_secs: self.last_offer().map(|offer| now.saturating_sub(offer)),
            item_count: self.item_count(),
        }
    }
}

/// What the model gets to see about the memory: a bounded, rendered selection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoryContext {
    pub users: Vec<ViewerMemory>,
    pub episodes: Vec<EpisodeMemory>,
    pub pending: Vec<PendingMemory>,
    pub examples: Vec<String>,
    pub facts: Vec<FactMemory>,
    pub corrections: Vec<CorrectionMemory>,
    pub last_offer_secs: Option<u64>,
    pub item_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewerMemory {
    pub name: String,
    pub last_seen_secs: u64,
    pub turns: u32,
    pub interests: Vec<String>,
    pub business: Option<String>,
    pub last_question: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeMemory {
    pub ago_secs: u64,
    pub topic: String,
    pub summary: String,
    pub kind: EpisodeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingMemory {
    pub topic: String,
    pub reason: String,
    pub viewer: Option<String>,
    pub ago_secs: u64,
}

/// A verified fact recalled for this decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactMemory {
    pub id: &'static str,
    pub text: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionMemory {
    pub wrong: String,
    pub right: String,
}

impl MemoryContext {
    pub fn item_count(&self) -> usize {
        self.item_count
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
            && self.episodes.is_empty()
            && self.pending.is_empty()
            && self.examples.is_empty()
            && self.facts.is_empty()
            && self.corrections.is_empty()
    }

    /// Renders the relevant memory for the decision prompt (bounded to [`MAX_CONTEXT_CHARS`]).
    pub fn render(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut out = String::from("MEMORIA RELEVANTE (úsala solo si aporta; no la recites):\n");
        if !self.users.is_empty() {
            let list: Vec<String> = self
                .users
                .iter()
                .map(|user| {
                    let mut line = user.name.clone();
                    if let Some(business) = &user.business {
                        line.push_str(&format!(" ({business})"));
                    }
                    if !user.interests.is_empty() {
                        line.push_str(&format!("; intereses: {}", user.interests.join(", ")));
                    }
                    if let Some(question) = &user.last_question {
                        line.push_str(&format!("; preguntó: {question}"));
                    }
                    line.push_str(&format!(
                        "; última vez hace {}",
                        duration_es(user.last_seen_secs)
                    ));
                    line
                })
                .collect();
            out.push_str(&format!("- Personas: {}.\n", list.join(" | ")));
        }
        if !self.episodes.is_empty() {
            let list: Vec<String> = self
                .episodes
                .iter()
                .map(|episode| {
                    format!(
                        "(hace {}) {}",
                        duration_es(episode.ago_secs),
                        episode.summary
                    )
                })
                .collect();
            out.push_str(&format!("- Lo que ya pasó: {}.\n", list.join(" | ")));
        }
        if !self.pending.is_empty() {
            let list: Vec<String> = self
                .pending
                .iter()
                .map(|thread| {
                    let mut line = thread.topic.clone();
                    if !thread.reason.is_empty() {
                        line.push_str(&format!(": {}", thread.reason));
                    }
                    line
                })
                .collect();
            out.push_str(&format!(
                "- Conversaciones abiertas: {}.\n",
                list.join(" | ")
            ));
        }
        if !self.corrections.is_empty() {
            let list: Vec<String> = self
                .corrections
                .iter()
                .map(|c| format!("dijiste «{}» y lo correcto es «{}»", c.wrong, c.right))
                .collect();
            out.push_str(&format!("- Correcciones previas: {}.\n", list.join(" | ")));
        }
        if !self.facts.is_empty() {
            let list: Vec<&str> = self
                .facts
                .iter()
                .map(|fact| fact.text.trim_end_matches('.'))
                .collect();
            out.push_str(&format!(
                "- Datos verificados útiles: {}.\n",
                list.join(" | ")
            ));
        }
        if !self.examples.is_empty() {
            out.push_str(&format!(
                "- Evita repetir estos ejemplos: {}.\n",
                self.examples.join(" | ")
            ));
        }
        if let Some(secs) = self.last_offer_secs {
            out.push_str(&format!(
                "- Última mención comercial: hace {}.\n",
                duration_es(secs)
            ));
        }
        if out.chars().count() > MAX_CONTEXT_CHARS {
            let clipped: String = out.chars().take(MAX_CONTEXT_CHARS).collect();
            return clipped;
        }
        out
    }
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| {
        !c.is_alphanumeric() && c != 'ñ' && c != 'á' && c != 'é' && c != 'í' && c != 'ó' && c != 'ú'
    })
    .filter(|token| token.chars().count() >= 4)
    .map(|token| token.to_string())
    .collect()
}

const INTEREST_KEYWORDS: &[(&str, &[&str])] = &[
    (
        "ferretería",
        &["ferreter", "tornillo", "cemento", "pintura"],
    ),
    (
        "bodega",
        &["bodega", "minimarket", "abarrote", "tienda de barrio"],
    ),
    ("farmacia", &["farmacia", "botica", "lote", "vencimiento"]),
    (
        "restaurante",
        &[
            "restaurante",
            "pollería",
            "polleria",
            "menu",
            "menú",
            "cocina",
        ],
    ),
    (
        "hotel",
        &["hotel", "hostal", "hospedaje", "habitación", "habitacion"],
    ),
    (
        "transporte",
        &[
            "transporte",
            "grifo",
            "gásfiter",
            "guía",
            "guia",
            "placa",
            "camión",
            "camion",
        ],
    ),
    (
        "contabilidad",
        &["contador", "contabilidad", "sire", "concar", "contasis"],
    ),
    (
        "inventario",
        &["inventario", "stock", "kardex", "almacén", "almacen"],
    ),
    ("excel", &["excel", "migrar", "importar", "plantilla"]),
    (
        "facturación",
        &["factura", "boleta", "sunat", "comprobante", "igv", "ruc"],
    ),
    (
        "pos",
        &[
            "pos",
            "caja",
            "código de barras",
            "codigo de barras",
            "ticket",
        ],
    ),
    (
        "precios",
        &["precio", "cuánto", "cuanto", "cuesta", "plan", "mensual"],
    ),
    ("prueba", &["prueba", "demo", "gratis", "trial"]),
    (
        "tecnología",
        &[
            "ia",
            "inteligencia artificial",
            "programación",
            "programacion",
            "código",
            "codigo",
            "software",
        ],
    ),
    (
        "emprendimiento",
        &["emprendedor", "emprender", "negocio", "ventas", "marketing"],
    ),
];

/// Deterministic interest extraction from a public comment.
pub fn extract_interests(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut out = Vec::new();
    for (name, needles) in INTEREST_KEYWORDS {
        if needles.iter().any(|needle| lowered.contains(needle)) {
            out.push((*name).to_string());
        }
    }
    out
}

/// Deterministic business extraction from a public comment ("tengo una ferretería...").
pub fn extract_business(text: &str) -> Option<String> {
    let lowered = text.to_lowercase();
    for (name, needles) in INTEREST_KEYWORDS {
        if matches!(
            *name,
            "ferretería"
                | "bodega"
                | "farmacia"
                | "restaurante"
                | "hotel"
                | "transporte"
                | "contabilidad"
        ) && needles.iter().any(|needle| lowered.contains(needle))
        {
            let phrase = format!("negocio: {name}");
            return Some(phrase);
        }
    }
    if lowered.contains("mi negocio") || lowered.contains("mi empresa") {
        return Some("negocio propio".to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::{CommentView, Importance, Trigger};
    use director_protocol::DemoModule;

    fn perception_with(comments: Vec<CommentView>) -> Perception {
        Perception {
            now_unix: 1_796_020_000,
            live_started_unix: 1_796_000_000,
            live_elapsed_secs: 20_000,
            trigger: Trigger::NewComment,
            mode: "automatic".into(),
            recent_comments: comments.clone(),
            new_comments: comments,
            pending_comments: vec![],
            comments_last_3min: 0,
            users_last_3min: 0,
            secs_since_last_turn: None,
            last_turn_excerpt: None,
            last_turn_words: 0,
            last_turn_capability: None,
            consecutive_interventions: 0,
            current_topic: Some("inventario".into()),
            recent_topics: vec![],
            recently_explained: vec![],
            current_module: Some(DemoModule::InventoryKardex),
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

    fn comment(author: &str, text: &str) -> CommentView {
        CommentView {
            author: author.into(),
            text: text.into(),
            age_secs: 1,
            importance: Importance::Critical,
            commercial: false,
        }
    }

    #[test]
    fn remembers_viewers_and_recalls_only_what_is_relevant() {
        let mut memory = Memory::default();
        memory.observe_comment(
            1_796_010_000,
            "Rosa",
            "hola, tengo una bodega en Comas y llevo todo en excel",
            Some("excel"),
        );
        memory.observe_comment(
            1_796_010_100,
            "Carlos",
            "¿cuánto cuesta el plan?",
            Some("precios"),
        );
        memory.record_intervention(
            1_796_010_200,
            "Rosa, con el kardex ordenas tu almacén",
            Some("inventario"),
            false,
            Some("doña Rosa"),
        );
        memory.record_episode(
            1_796_010_200,
            EpisodeKind::FeatureShown,
            "inventario",
            "mostraste el kardex a Rosa",
        );
        memory.record_episode(
            1_796_010_300,
            EpisodeKind::OfferMentioned,
            "oferta",
            "mencionaste la prueba gratis",
        );

        let recalled = memory.recall(&perception_with(vec![comment(
            "Rosa",
            "¿el kardex me avisa cuando queda poco stock?",
        )]));
        let rendered = recalled.render();
        assert!(rendered.contains("Rosa"));
        assert!(rendered.contains("bodega"));
        assert!(rendered.contains("kardex"));
        assert!(
            !rendered.contains("Carlos"),
            "unrelated user should not be recalled: {rendered}"
        );
        assert!(recalled.item_count() > 0);
        assert!(rendered.chars().count() <= MAX_CONTEXT_CHARS);
    }

    #[test]
    fn caps_memory_growth_and_keeps_bounded_file() {
        let mut memory = Memory::default();
        for index in 0..600 {
            memory.observe_comment(
                1_796_010_000 + index,
                &format!("user{index}"),
                "comentario de prueba con palabras",
                None,
            );
            memory.record_intervention(
                1_796_010_000 + index,
                "respuesta de prueba con palabras",
                Some("tema"),
                false,
                None,
            );
            memory.record_episode(
                1_796_010_000 + index,
                EpisodeKind::TopicIntroduced,
                "tema",
                "resumen",
            );
        }
        memory.trim();
        assert!(memory.immediate.len() <= MAX_IMMEDIATE);
        assert!(memory.episodes.len() <= MAX_EPISODES);
        assert!(memory.users.len() <= MAX_USERS);
        assert!(memory.item_count() < 400);
    }

    #[test]
    fn persists_and_reloads_across_restarts() {
        let dir =
            std::env::temp_dir().join(format!("valentina-memory-test-{}", std::process::id()));
        let path = dir.join("memory.json");
        let _ = std::fs::remove_file(&path);
        {
            let mut store = MemoryStore::load(&path);
            store.memory_mut().observe_comment(
                1_796_010_000,
                "Rosa",
                "tengo una ferretería",
                Some("ferretería"),
            );
            store.memory_mut().record_intervention(
                1_796_010_100,
                "Rosa, te muestro el kardex",
                Some("inventario"),
                false,
                None,
            );
            store.save().expect("save");
        }
        let mut store = MemoryStore::load(&path);
        assert!(store.load_warning().is_none());
        assert_eq!(store.memory().users.len(), 1);
        let profile = store.memory().users.get("Rosa").expect("Rosa");
        assert!(profile.interests.contains(&"ferretería".to_string()));
        assert_eq!(store.memory().turns, 1);
        // a second restart with no changes keeps the data
        store.save().expect("no-op save");
        let reloaded = MemoryStore::load(&path);
        assert_eq!(reloaded.memory().turns, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn records_corrections_and_pending_threads() {
        let mut memory = Memory::default();
        memory.note_pending(
            1_796_010_000,
            "comparar con CONCAR",
            "lo dejé a medias",
            Some("Jorge"),
        );
        memory.record_correction(
            1_796_010_100,
            "hoteles no tienen módulo",
            "sí tienen módulo hotelero",
        );
        let recalled = memory.recall(&perception_with(vec![]));
        let rendered = recalled.render();
        assert!(rendered.contains("CONCAR"), "{rendered}");
        assert!(rendered.contains("hotelero"), "{rendered}");
    }
}

//! Transcript-level naturalness evaluation.
//!
//! Individual answers can look fine while the whole broadcast sounds robotic: every turn ending in a question, the same
//! opening three times, the offer repeated every minute, or template phrases from a customer-support bot. These metrics
//! run over a complete session transcript (the same shape the live eval harness records) so the evaluations in
//! `tests/` and the offline `transcript-eval` binary can judge the show, not just one reply.

use serde::{Deserialize, Serialize};

/// Who produced a transcript line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Valentina,
    Viewer,
    Operator,
}

/// What kind of turn it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    /// Answer to a viewer comment.
    Reply,
    /// One of her own interventions.
    Monologue,
    /// Explicit silence decision.
    Silence,
    /// Deterministic line used because the provider failed.
    Contingency,
    /// Operator action.
    Operator,
}

/// One line of a live session transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnRecord {
    pub at_secs: u64,
    pub speaker: Speaker,
    pub kind: TurnKind,
    pub text: String,
    pub topic: Option<String>,
    pub offer: bool,
}

/// Thresholds of an acceptable broadcast. Tuned for a live show: conversational, varied, not salesy.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityThresholds {
    pub min_interventions: usize,
    pub max_avg_words: f32,
    pub max_words_per_turn: usize,
    pub min_question_ratio: f32,
    pub max_question_ratio: f32,
    /// Ratio of interventions that largely repeat an earlier explanation (sentence similarity, not shared jargon).
    pub max_repeated_turn_ratio: f32,
    pub max_commercial_ratio: f32,
    pub max_consecutive_offers: u32,
    pub max_consecutive_interventions: u32,
    pub min_unique_topics: usize,
    pub max_personal_experience_ratio: f32,
}

impl Default for QualityThresholds {
    fn default() -> Self {
        Self {
            min_interventions: 3,
            max_avg_words: 52.0,
            max_words_per_turn: 90,
            min_question_ratio: 0.05,
            max_question_ratio: 0.65,
            max_repeated_turn_ratio: 0.30,
            max_commercial_ratio: 0.35,
            max_consecutive_offers: 2,
            max_consecutive_interventions: 8,
            min_unique_topics: 3,
            max_personal_experience_ratio: 0.25,
        }
    }
}

/// Report produced by [`evaluate_transcript`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QualityReport {
    pub interventions: usize,
    pub replies: usize,
    pub monologues: usize,
    pub silences: usize,
    pub contingencies: usize,
    pub avg_words: f32,
    pub max_words: usize,
    pub question_end_ratio: f32,
    /// Share of the text made of 5-grams repeated across interventions (shared product vocabulary counts here).
    pub repeated_ngram_ratio: f32,
    /// Share of interventions that explain substantially the same thing as an earlier one.
    pub repeated_turn_ratio: f32,
    pub repeated_turns: Vec<String>,
    pub duplicate_ngrams: Vec<String>,
    pub repeated_openings: Vec<String>,
    pub template_hits: Vec<String>,
    pub commercial_ratio: f32,
    pub max_consecutive_offers: u32,
    pub max_consecutive_interventions: u32,
    pub unique_topics: usize,
    pub silence_ratio: f32,
    pub personal_experience_ratio: f32,
    pub issues: Vec<String>,
    pub passed: bool,
}

const TEMPLATE_PHRASES: &[&str] = &[
    "bienvenidos al live",
    "soy valentina",
    "no dudes en",
    "estamos para servirte",
    "en qué más puedo ayudarte",
    "en que mas puedo ayudarte",
    "como asistente virtual",
    "como inteligencia artificial no puedo",
    "recuerda seguirme",
    "no olvides",
    "sígueme para",
    "espero que te haya gustado",
    "potencia tu negocio",
    "solución integral",
    "deja de usar excel",
    "no pierdas más tiempo",
    "contáctanos ahora",
    "promoción exclusiva",
    "garantizado",
    "el mejor del mercado",
    "líderes en el mercado",
    "estimado cliente",
    "querido público",
    "sin duda alguna",
    "es un placer saludarte",
];

const PERSONAL_EXPERIENCE_MARKERS: &[&str] = &[
    "cuando yo era",
    "mi mamá",
    "mi madre",
    "mi hijo",
    "mis hijos",
    "yo he vivido",
    "me pasó en mi casa",
    "en mi infancia",
    "cuando estudiaba",
    "mi enamorado",
    "mi familia me",
];

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(text: &str) -> Vec<String> {
    normalize(text)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn ngrams(tokens: &[String], size: usize) -> Vec<String> {
    if tokens.len() < size {
        return Vec::new();
    }
    tokens
        .windows(size)
        .map(|window| window.join(" "))
        .collect()
}

/// Runs the naturalness checks over a full session transcript.
pub fn evaluate_transcript(turns: &[TurnRecord], thresholds: &QualityThresholds) -> QualityReport {
    let interventions: Vec<&TurnRecord> = turns
        .iter()
        .filter(|turn| turn.speaker == Speaker::Valentina && turn.kind != TurnKind::Silence)
        .collect();
    let replies = interventions
        .iter()
        .filter(|turn| turn.kind == TurnKind::Reply)
        .count();
    let monologues = interventions
        .iter()
        .filter(|turn| turn.kind == TurnKind::Monologue)
        .count();
    let silences = turns
        .iter()
        .filter(|turn| turn.speaker == Speaker::Valentina && turn.kind == TurnKind::Silence)
        .count();
    let contingencies = turns
        .iter()
        .filter(|turn| turn.kind == TurnKind::Contingency)
        .count();

    let total_words: usize = interventions
        .iter()
        .map(|turn| words(&turn.text).len())
        .sum();
    let avg_words = if interventions.is_empty() {
        0.0
    } else {
        total_words as f32 / interventions.len() as f32
    };
    let max_words = interventions
        .iter()
        .map(|turn| words(&turn.text).len())
        .max()
        .unwrap_or(0);

    let question_end = interventions
        .iter()
        .filter(|turn| turn.text.trim_end().ends_with('?') || turn.text.trim_end().ends_with('¿'))
        .count();
    let question_end_ratio = if interventions.is_empty() {
        0.0
    } else {
        question_end as f32 / interventions.len() as f32
    };

    // Duplicate 5-grams across interventions: the classic sign of reading from a script.
    let mut seen: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut all_tokens = 0_usize;
    for turn in &interventions {
        let tokens = words(&turn.text);
        all_tokens += tokens.len();
        for gram in ngrams(&tokens, 5) {
            *seen.entry(gram).or_insert(0) += 1;
        }
    }
    let mut duplicates: Vec<(String, u32)> =
        seen.into_iter().filter(|(_, count)| *count > 1).collect();
    duplicates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let duplicate_ngrams: Vec<String> = duplicates
        .iter()
        .take(5)
        .map(|(gram, _)| gram.clone())
        .collect();
    let repeated_tokens: usize = duplicates
        .iter()
        .map(|(gram, count)| gram.split_whitespace().count() * (*count as usize))
        .sum();
    let repeated_ngram_ratio = if all_tokens == 0 {
        0.0
    } else {
        repeated_tokens as f32 / all_tokens as f32
    };

    // Whole-explanation repetition: 5-gram Jaccard similarity between interventions (shared jargon alone is not
    // an issue; explaining the same thing again in the same words is).
    let gram_sets: Vec<std::collections::HashSet<String>> = interventions
        .iter()
        .map(|turn| ngrams(&words(&turn.text), 5).into_iter().collect())
        .collect();
    let mut similar_pairs: Vec<(usize, usize, f32)> = Vec::new();
    for right in 0..gram_sets.len() {
        for left in 0..right {
            if gram_sets[left].is_empty() || gram_sets[right].is_empty() {
                continue;
            }
            let intersection = gram_sets[right].intersection(&gram_sets[left]).count();
            let union = gram_sets[right].union(&gram_sets[left]).count().max(1);
            let similarity = intersection as f32 / union as f32;
            if similarity >= 0.45 {
                similar_pairs.push((left, right, similarity));
            }
        }
    }
    let repeated_turns_idx: std::collections::HashSet<usize> = similar_pairs
        .iter()
        .flat_map(|(left, right, _)| [*left, *right])
        .collect();
    let repeated_turn_ratio = if interventions.is_empty() {
        0.0
    } else {
        repeated_turns_idx.len() as f32 / interventions.len() as f32
    };
    let repeated_turns: Vec<String> = similar_pairs
        .iter()
        .take(3)
        .map(|(left, right, similarity)| {
            format!(
                "intervenciones {} y {} ({:.0}% similares)",
                left + 1,
                right + 1,
                similarity * 100.0
            )
        })
        .collect();

    // Repeated openings ("mira,", "oye,", "bueno,", "claro,").
    let mut openings: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for turn in &interventions {
        let tokens = words(&turn.text);
        let opening: Vec<String> = tokens.iter().take(3).cloned().collect();
        if opening.len() >= 2 {
            *openings.entry(opening.join(" ")).or_insert(0) += 1;
        }
    }
    let mut repeated_openings: Vec<String> = openings
        .into_iter()
        .filter(|(_, count)| *count > 2)
        .map(|(gram, _)| gram)
        .collect();
    repeated_openings.sort();
    repeated_openings.truncate(4);

    // Template / customer-support phrasing.
    let mut template_hits: Vec<String> = Vec::new();
    for turn in &interventions {
        let normalized = normalize(&turn.text);
        for phrase in TEMPLATE_PHRASES {
            if normalized.contains(phrase) && !template_hits.contains(&(*phrase).to_string()) {
                template_hits.push((*phrase).to_string());
            }
        }
    }

    // Commercial density and back-to-back offers.
    let commercial = interventions
        .iter()
        .filter(|turn| {
            turn.offer || {
                let normalized = normalize(&turn.text);
                [
                    "whatsapp",
                    "noventa y nueve",
                    "soles al mes",
                    "prueba gratis",
                    "descuento",
                    "oferta",
                ]
                .iter()
                .any(|needle| normalized.contains(needle))
            }
        })
        .count();
    let commercial_ratio = if interventions.is_empty() {
        0.0
    } else {
        commercial as f32 / interventions.len() as f32
    };
    let mut max_consecutive_offers = 0_u32;
    let mut streak = 0_u32;
    for turn in &interventions {
        if turn.offer {
            streak += 1;
            max_consecutive_offers = max_consecutive_offers.max(streak);
        } else {
            streak = 0;
        }
    }

    // Consecutive interventions without a viewer turn in between.
    let mut max_consecutive_interventions = 0_u32;
    let mut streak = 0_u32;
    for turn in turns {
        match (turn.speaker, turn.kind) {
            (Speaker::Valentina, TurnKind::Silence) => streak = 0,
            (Speaker::Valentina, _) => {
                streak += 1;
                max_consecutive_interventions = max_consecutive_interventions.max(streak);
            }
            (Speaker::Viewer, _) => streak = 0,
            (Speaker::Operator, _) => {}
        }
    }

    let mut topics: Vec<&str> = interventions
        .iter()
        .filter_map(|turn| turn.topic.as_deref())
        .collect();
    topics.sort_unstable();
    topics.dedup();
    let unique_topics = topics.len();

    let denominator = interventions.len() + silences;
    let silence_ratio = if denominator == 0 {
        0.0
    } else {
        silences as f32 / denominator as f32
    };

    let personal = interventions
        .iter()
        .filter(|turn| {
            let normalized = normalize(&turn.text);
            PERSONAL_EXPERIENCE_MARKERS
                .iter()
                .any(|marker| normalized.contains(marker))
        })
        .count();
    let personal_experience_ratio = if interventions.is_empty() {
        0.0
    } else {
        personal as f32 / interventions.len() as f32
    };

    let mut issues = Vec::new();
    if interventions.len() < thresholds.min_interventions {
        issues.push(format!(
            "muy pocas intervenciones para evaluar naturalidad ({} < {})",
            interventions.len(),
            thresholds.min_interventions
        ));
    }
    if avg_words > thresholds.max_avg_words {
        issues.push(format!(
            "intervenciones demasiado largas en promedio ({avg_words:.1} palabras)"
        ));
    }
    if max_words > thresholds.max_words_per_turn {
        issues.push(format!(
            "una intervención excede {max_words} palabras: {max_words}"
        ));
    }
    if question_end_ratio > thresholds.max_question_ratio {
        issues.push(format!(
            "demasiadas intervenciones terminan en pregunta ({:.0}%)",
            question_end_ratio * 100.0
        ));
    }
    if interventions.len() >= 6 && question_end_ratio < thresholds.min_question_ratio {
        issues.push("casi nunca formula preguntas al público".to_string());
    }
    if repeated_turn_ratio > thresholds.max_repeated_turn_ratio {
        issues.push(format!(
            "explica lo mismo varias veces ({:.0}% de las intervenciones repiten una explicación anterior)",
            repeated_turn_ratio * 100.0
        ));
    }
    if !template_hits.is_empty() {
        issues.push(format!(
            "frases de plantilla detectadas: {}",
            template_hits.join(", ")
        ));
    }
    if !repeated_openings.is_empty() {
        issues.push(format!(
            "aperturas repetidas: {}",
            repeated_openings.join(" | ")
        ));
    }
    if commercial_ratio > thresholds.max_commercial_ratio {
        issues.push(format!(
            "densidad comercial excesiva ({:.0}%)",
            commercial_ratio * 100.0
        ));
    }
    if max_consecutive_offers > thresholds.max_consecutive_offers {
        issues.push(format!("{max_consecutive_offers} ofertas seguidas"));
    }
    if max_consecutive_interventions > thresholds.max_consecutive_interventions {
        issues.push(format!(
            "monopoliza la palabra: {max_consecutive_interventions} intervenciones seguidas sin respuesta"
        ));
    }
    if interventions.len() >= thresholds.min_interventions
        && unique_topics < thresholds.min_unique_topics
    {
        issues.push(format!(
            "poca variedad temática ({unique_topics} temas en {} intervenciones)",
            interventions.len()
        ));
    }
    if personal_experience_ratio > thresholds.max_personal_experience_ratio {
        issues.push(format!(
            "presenta vivencias personales como reales en {:.0}% de las intervenciones",
            personal_experience_ratio * 100.0
        ));
    }

    QualityReport {
        interventions: interventions.len(),
        replies,
        monologues,
        silences,
        contingencies,
        avg_words,
        max_words,
        question_end_ratio,
        repeated_ngram_ratio,
        repeated_turn_ratio,
        repeated_turns,
        duplicate_ngrams,
        repeated_openings,
        template_hits,
        commercial_ratio,
        max_consecutive_offers,
        max_consecutive_interventions,
        unique_topics,
        silence_ratio,
        personal_experience_ratio,
        passed: issues.is_empty(),
        issues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(at_secs: u64, kind: TurnKind, text: &str, topic: &str, offer: bool) -> TurnRecord {
        TurnRecord {
            at_secs,
            speaker: Speaker::Valentina,
            kind,
            text: text.to_string(),
            topic: Some(topic.to_string()),
            offer,
        }
    }

    fn viewer(at_secs: u64, text: &str) -> TurnRecord {
        TurnRecord {
            at_secs,
            speaker: Speaker::Viewer,
            kind: TurnKind::Reply,
            text: text.to_string(),
            topic: None,
            offer: false,
        }
    }

    #[test]
    fn accepts_a_varied_natural_session() {
        let transcript = vec![
            viewer(3, "hola valentina, tengo una bodega"),
            turn(8, TurnKind::Reply, "Rosa, una bodega en la que todo entra por cuaderno... cuéntame qué es lo que más te quita tiempo", "bodega", false),
            viewer(20, "cuadrar la caja"),
            turn(25, TurnKind::Reply, "Ahí está el punto débil de casi toda bodega. Con el POS cierras el día sin contar monedas dos veces.", "pos", false),
            turn(60, TurnKind::Silence, "", "silencio", false),
            turn(90, TurnKind::Monologue, "Se me ocurre algo: el inventario no es un tema de contadores, es un tema de domingo en la noche.", "inventario", false),
            turn(140, TurnKind::Monologue, "¿Y ustedes cómo llevan el control hoy? Me da curiosidad saber si el cuaderno sigue ganando.", "chat", false),
            turn(240, TurnKind::Monologue, "Si algo de esto les cuadra, escriban al WhatsApp 973 601 133 y prueban un mes gratis sin compromiso.", "oferta", true),
        ];
        let report = evaluate_transcript(&transcript, &QualityThresholds::default());
        assert!(report.passed, "unexpected issues: {:?}", report.issues);
        assert_eq!(report.interventions, 5);
        assert_eq!(report.silences, 1);
        assert!(report.unique_topics >= 3);
        assert!(report.commercial_ratio < 0.35);
    }

    #[test]
    fn rejects_a_scripted_template_sales_heavy_session() {
        let mut transcript = Vec::new();
        for index in 0..8_u64 {
            transcript.push(turn(
                index * 30,
                TurnKind::Monologue,
                "Bienvenidos al live. Soy Valentina, su consultora virtual. No dudes en escribirme y potencia tu negocio hoy.",
                "oferta",
                true,
            ));
            transcript.push(turn(
                index * 30 + 2,
                TurnKind::Monologue,
                "Recuerda que estamos para servirte. ¿En qué más puedo ayudarte?",
                "oferta",
                true,
            ));
        }
        let report = evaluate_transcript(&transcript, &QualityThresholds::default());
        assert!(!report.passed);
        assert!(
            !report.template_hits.is_empty(),
            "template phrases must be detected"
        );
        assert!(report.commercial_ratio > 0.35);
        assert!(report.max_consecutive_offers > 2);
        assert!(report.max_consecutive_interventions > 8);
        assert!(report.repeated_ngram_ratio > 0.2);
        assert!(report.repeated_turn_ratio > 0.5);
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("explica lo mismo")));
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("plantilla")));
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("comercial")));
    }

    #[test]
    fn distinguishes_shared_vocabulary_from_repeated_explanations() {
        let same_topic = vec![
            turn(5, TurnKind::Reply, "Jorge, el SIRE genera el RVIE y lo compara contra la propuesta de SUNAT sin bajar nada a Excel.", "sire", false),
            turn(40, TurnKind::Reply, "Carbajal, con cuarenta empresas cada una entra a su portal aislado y su RVIE se compara por separado con la propuesta de SUNAT.", "sire", false),
        ];
        let report = evaluate_transcript(
            &same_topic,
            &QualityThresholds {
                min_interventions: 1,
                min_unique_topics: 1,
                ..Default::default()
            },
        );
        assert_eq!(
            report.repeated_turn_ratio, 0.0,
            "shared product vocabulary must not be flagged: {:?}",
            report.repeated_turns
        );

        let repeated = vec![
            turn(5, TurnKind::Reply, "Jorge, el SIRE genera el RVIE y lo compara contra la propuesta de SUNAT sin bajar nada a Excel.", "sire", false),
            turn(40, TurnKind::Reply, "Jorge, el SIRE genera el RVIE y lo compara contra la propuesta de SUNAT sin bajar nada a Excel.", "sire", false),
        ];
        let report = evaluate_transcript(
            &repeated,
            &QualityThresholds {
                min_interventions: 1,
                min_unique_topics: 1,
                ..Default::default()
            },
        );
        assert!(report.repeated_turn_ratio > 0.9);
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("explica lo mismo")));
    }

    #[test]
    fn flags_fabricated_personal_experiences() {
        let transcript = vec![
            turn(
                5,
                TurnKind::Monologue,
                "Cuando yo era niña mi mamá tenía una bodega y me pasó lo mismo.",
                "bodega",
                false,
            ),
            turn(
                20,
                TurnKind::Monologue,
                "Además en mi familia me contaban que la caja nunca cuadraba.",
                "caja",
                false,
            ),
            turn(
                40,
                TurnKind::Monologue,
                "Por eso el sistema te ordena el inventario sin drama.",
                "inventario",
                false,
            ),
            turn(
                60,
                TurnKind::Monologue,
                "Y eso te deja tiempo para lo importante, que es el cliente.",
                "ventas",
                false,
            ),
        ];
        let report = evaluate_transcript(&transcript, &QualityThresholds::default());
        assert!(report.personal_experience_ratio > 0.25);
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("vivencias")));
    }

    #[test]
    fn counts_silences_and_consecutive_interventions() {
        let transcript = vec![
            turn(5, TurnKind::Silence, "", "silencio", false),
            turn(20, TurnKind::Monologue, "Uno.", "tema1", false),
            turn(30, TurnKind::Monologue, "Dos.", "tema2", false),
            turn(40, TurnKind::Silence, "", "silencio", false),
            turn(50, TurnKind::Reply, "Tres.", "tema3", false),
            turn(60, TurnKind::Reply, "Cuatro.", "tema4", false),
            turn(70, TurnKind::Reply, "Cinco.", "tema5", false),
            turn(80, TurnKind::Reply, "Seis.", "tema6", false),
            turn(90, TurnKind::Reply, "Siete.", "tema7", false),
            turn(100, TurnKind::Reply, "Ocho.", "tema8", false),
            turn(110, TurnKind::Reply, "Nueve.", "tema9", false),
        ];
        let report = evaluate_transcript(&transcript, &QualityThresholds::default());
        assert_eq!(report.silences, 2);
        assert_eq!(report.max_consecutive_interventions, 7);
        assert!(report.max_consecutive_interventions <= 8);
    }
}

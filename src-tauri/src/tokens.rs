//! Demo-session random values. Token resolution lives in
//! `snipsy_core::tokens` so the CLI previews snippets exactly as delivered.

use std::collections::HashMap;
use std::sync::Mutex;

pub use snipsy_core::tokens::{random_string, resolve, Piece, Resolved, Values};

// ─── Random values, frozen per demo session ────────────────────────────────

static DEMO_RANDOM: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// Starts a demo session: `{{random:N}}` keeps one value per length until
/// the session ends, so the same name repeats across snippets.
pub fn start_demo_session() {
    if let Ok(mut session) = DEMO_RANDOM.lock() {
        *session = Some(HashMap::new());
    }
}

pub fn end_demo_session() {
    if let Ok(mut session) = DEMO_RANDOM.lock() {
        *session = None;
    }
}

/// One value per length for a single delivery, so repeated `{{random:N}}`
/// tokens agree even outside a demo session.
pub fn random_for_delivery() -> impl FnMut(u32) -> String {
    let mut values: HashMap<u32, String> = HashMap::new();
    move |length| {
        values
            .entry(length)
            .or_insert_with(|| random_value(length))
            .clone()
    }
}

pub fn random_value(length: u32) -> String {
    match DEMO_RANDOM.lock() {
        Ok(mut session) => random_in(&mut session, length, &mut fastrand::Rng::new()),
        Err(_) => random_string(length, &mut fastrand::Rng::new()),
    }
}

fn random_in(
    session: &mut Option<HashMap<u32, String>>,
    length: u32,
    rng: &mut fastrand::Rng,
) -> String {
    match session {
        Some(values) => values
            .entry(length)
            .or_insert_with(|| random_string(length, rng))
            .clone(),
        None => random_string(length, rng),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_random_tokens_agree_within_one_delivery() {
        let mut random = random_for_delivery();
        let first = random(8);
        assert_eq!(first, random(8));
        assert_eq!(random(6).len(), 6);
    }

    #[test]
    fn random_values_repeat_within_a_demo_session_only() {
        let mut rng = fastrand::Rng::with_seed(1);
        let mut none = None;
        let first = random_in(&mut none, 8, &mut rng);
        assert_eq!(first.len(), 8);
        assert!(first
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        assert_ne!(first, random_in(&mut none, 8, &mut rng));

        let mut session = Some(HashMap::new());
        let frozen = random_in(&mut session, 8, &mut rng);
        assert_eq!(frozen, random_in(&mut session, 8, &mut rng));
        assert_ne!(frozen, random_in(&mut session, 6, &mut rng)[..]);
    }
}

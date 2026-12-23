//! Pure readability formulas and documented Complexity Score.

pub const DEFAULT_WPM: u32 = 238;
pub const MIN_WPM: u32 = 50;
pub const MAX_WPM: u32 = 1000;

pub fn clamp_wpm(wpm: Option<u32>) -> u32 {
    wpm.unwrap_or(DEFAULT_WPM).clamp(MIN_WPM, MAX_WPM)
}

/// Heuristic English syllable counter: count vowel groups and subtract a
/// silent trailing `e`, with a floor of one syllable per word.
pub fn syllable_count(word: &str) -> usize {
    let lowercase: String = word
        .chars()
        .filter(|ch| ch.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    if lowercase.is_empty() {
        return 0;
    }
    if lowercase.len() <= 3 {
        return 1;
    }

    let mut syllables = 0usize;
    let mut previous_vowel = false;
    for ch in lowercase.chars() {
        let vowel = matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
        if vowel && !previous_vowel {
            syllables += 1;
        }
        previous_vowel = vowel;
    }

    if lowercase.ends_with('e')
        && !lowercase.ends_with("le")
        && !lowercase.ends_with("ee")
        && syllables > 1
    {
        syllables -= 1;
    }
    syllables.max(1)
}

pub fn flesch_kincaid_grade(words: usize, sentences: usize, syllables: usize) -> f64 {
    if words == 0 || sentences == 0 {
        return 0.0;
    }
    let words_per_sentence = words as f64 / sentences as f64;
    let syllables_per_word = syllables as f64 / words as f64;
    0.39 * words_per_sentence + 11.8 * syllables_per_word - 15.59
}

pub fn flesch_reading_ease(words: usize, sentences: usize, syllables: usize) -> f64 {
    if words == 0 || sentences == 0 {
        return 0.0;
    }
    let words_per_sentence = words as f64 / sentences as f64;
    let syllables_per_word = syllables as f64 / words as f64;
    (206.835 - 1.015 * words_per_sentence - 84.6 * syllables_per_word).clamp(0.0, 100.0)
}

/// Map Flesch-Kincaid grade to the five labels used by the UI.
/// Grades 6–8 are Middle school and 9–12 are High school; decimals within a
/// grade keep that grade's band (e.g. 8.9 is Middle school, 9.0 High school).
pub fn readability_label(flesch_kincaid_grade: f64) -> &'static str {
    if flesch_kincaid_grade < 6.0 {
        "Elementary"
    } else if flesch_kincaid_grade < 9.0 {
        "Middle school"
    } else if flesch_kincaid_grade < 13.0 {
        "High school"
    } else if flesch_kincaid_grade < 17.0 {
        "College"
    } else {
        "Graduate"
    }
}

/// Complexity Score (0-100):
///
/// `100 * (0.45 * clamp(avg_sentence_words / 30)
///        + 0.35 * clamp(avg_syllables_per_word / 3)
///        + 0.20 * clamp(rare_word_ratio / 0.25))`
///
/// A rare word is one with three or more syllables. All components are
/// clamped to 0..1 so the weighted blend stays in 0..100.
pub fn complexity_score(
    average_words_per_sentence: f64,
    average_syllables_per_word: f64,
    rare_word_ratio: f64,
) -> u8 {
    let sentence_component = (average_words_per_sentence / 30.0).clamp(0.0, 1.0);
    let syllable_component = (average_syllables_per_word / 3.0).clamp(0.0, 1.0);
    let rare_component = (rare_word_ratio / 0.25).clamp(0.0, 1.0);
    let score =
        100.0 * (0.45 * sentence_component + 0.35 * syllable_component + 0.20 * rare_component);
    score.round().clamp(0.0, 100.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syllables_are_reasonable_for_common_words() {
        for word in ["cat", "the", "little", "orange", "personality", "beautiful"] {
            assert!(syllable_count(word) >= 1, "{word}");
        }
        assert_eq!(syllable_count("cat"), 1);
        assert_eq!(syllable_count("little"), 2);
        assert!(syllable_count("personality") >= 4);
        assert_eq!(syllable_count(""), 0);
    }

    #[test]
    fn flesch_formulas_are_stable_for_simple_text() {
        let grade = flesch_kincaid_grade(10, 2, 12);
        assert!((grade - (0.39 * 5.0 + 11.8 * 1.2 - 15.59)).abs() < 1e-9);
        let ease = flesch_reading_ease(10, 2, 12);
        assert!(ease > 0.0 && ease <= 100.0);
        assert_eq!(flesch_kincaid_grade(0, 2, 0), 0.0);
    }

    #[test]
    fn readability_labels_cover_all_five_bands_and_decimal_boundaries() {
        assert_eq!(readability_label(4.0), "Elementary");
        assert_eq!(readability_label(5.9), "Elementary");
        assert_eq!(readability_label(5.99), "Elementary");
        assert_eq!(readability_label(6.0), "Middle school");
        assert_eq!(readability_label(6.1), "Middle school");
        assert_eq!(readability_label(8.0), "Middle school");
        assert_eq!(readability_label(8.9), "Middle school");
        assert_eq!(readability_label(9.0), "High school");
        assert_eq!(readability_label(9.1), "High school");
        assert_eq!(readability_label(11.0), "High school");
        assert_eq!(readability_label(12.9), "High school");
        assert_eq!(readability_label(13.0), "College");
        assert_eq!(readability_label(15.0), "College");
        assert_eq!(readability_label(16.9), "College");
        assert_eq!(readability_label(17.0), "Graduate");
        assert_eq!(readability_label(18.0), "Graduate");
    }

    #[test]
    fn complexity_score_is_clamped_and_responsive() {
        assert_eq!(complexity_score(0.0, 0.0, 0.0), 0);
        assert_eq!(complexity_score(60.0, 6.0, 0.5), 100);
        let mid = complexity_score(15.0, 1.5, 0.125);
        assert_eq!(mid, 50);
    }

    #[test]
    fn wpm_default_and_clamp() {
        assert_eq!(clamp_wpm(None), 238);
        assert_eq!(clamp_wpm(Some(10)), 50);
        assert_eq!(clamp_wpm(Some(5000)), 1000);
    }
}

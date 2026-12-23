use std::ops::Range;

/// A word and its byte offsets in the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || is_combining_mark(ch)
}

fn is_join_char(ch: char) -> bool {
    matches!(ch, '\'' | '’' | '‘' | '-')
}

fn word_ranges(text: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut ranges = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if !is_word_char(chars[index].1) {
            index += 1;
            continue;
        }
        let start = chars[index].0;
        index += 1;
        while index < chars.len() {
            if is_word_char(chars[index].1) {
                index += 1;
                continue;
            }
            if is_join_char(chars[index].1)
                && index + 1 < chars.len()
                && is_word_char(chars[index - 1].1)
                && is_word_char(chars[index + 1].1)
            {
                index += 1;
                continue;
            }
            break;
        }
        let end = chars
            .get(index)
            .map(|(offset, _)| *offset)
            .unwrap_or(text.len());
        ranges.push(start..end);
    }
    ranges
}

/// Words contain letters or numbers. Apostrophes and hyphens join their
/// neighbours, so contractions and compound words remain single words.
pub fn words(text: &str) -> Vec<Word<'_>> {
    word_ranges(text)
        .into_iter()
        .filter_map(|range| {
            let token = &text[range.clone()];
            if !token.chars().any(char::is_alphanumeric) {
                return None;
            }
            Some(Word {
                text: token,
                start: range.start,
                end: range.end,
            })
        })
        .collect()
}

pub fn lowercase_word(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace(['’', '‘'], "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_keep_contractions_hyphens_and_offsets() {
        let text = "I’d net-sum, isn’t 3.14.";
        let found = words(text);
        assert_eq!(
            found.iter().map(|word| word.text).collect::<Vec<_>>(),
            vec!["I’d", "net-sum", "isn’t", "3", "14"]
        );
        for word in found {
            assert_eq!(&text[word.start..word.end], word.text);
        }
    }

    #[test]
    fn lowercase_normalises_apostrophes() {
        assert_eq!(lowercase_word("I’D"), "i'd");
    }

    #[test]
    fn emoji_and_punctuation_are_not_words() {
        assert!(words("😀 — !").is_empty());
    }
}

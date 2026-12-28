use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// Start of the character after `index`.
pub fn next_boundary(text: &str, index: usize) -> usize {
    text[index..]
        .graphemes(true)
        .next()
        .map_or(text.len(), |grapheme| index + grapheme.len())
}

/// Start of the character before `index`.
pub fn previous_boundary(text: &str, index: usize) -> usize {
    text[..index]
        .graphemes(true)
        .next_back()
        .map_or(0, |grapheme| index - grapheme.len())
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Symbol,
}

fn class(character: char) -> Class {
    if character.is_whitespace() {
        Class::Space
    } else if character.is_alphanumeric() || character == '_' {
        Class::Word
    } else {
        Class::Symbol
    }
}

/// End of the word at or after `index`.
pub fn next_word(text: &str, index: usize) -> usize {
    let mut rest = text[index..].char_indices().peekable();
    while rest
        .next_if(|(_, character)| class(*character) == Class::Space)
        .is_some()
    {}
    let Some(kind) = rest.peek().map(|(_, character)| class(*character)) else {
        return text.len();
    };
    while rest.next_if(|(_, character)| class(*character) == kind).is_some() {}
    rest.peek().map_or(text.len(), |(offset, _)| index + offset)
}

/// Start of the word at or before `index`.
pub fn previous_word(text: &str, index: usize) -> usize {
    let mut rest = text[..index].char_indices().rev().peekable();
    while rest
        .next_if(|(_, character)| class(*character) == Class::Space)
        .is_some()
    {}
    let Some(kind) = rest.peek().map(|(_, character)| class(*character)) else {
        return 0;
    };
    let mut start = 0;
    while let Some((offset, _)) = rest.next_if(|(_, character)| class(*character) == kind) {
        start = offset;
    }
    start
}

/// The word, run of symbols or run of spaces around `index`.
pub fn word_at(text: &str, index: usize) -> Range<usize> {
    let after = text[index..].chars().next();
    let before = text[..index].chars().next_back();
    // Between a word and something else, the word wins.
    let kind = match (before.map(class), after.map(class)) {
        (Some(Class::Word), _) | (_, Some(Class::Word)) => Class::Word,
        (_, Some(kind)) | (Some(kind), None) => kind,
        (None, None) => return index..index,
    };
    let start = text[..index]
        .char_indices()
        .rev()
        .take_while(|(_, character)| class(*character) == kind)
        .last()
        .map_or(index, |(offset, _)| offset);
    let end = text[index..]
        .char_indices()
        .find(|(_, character)| class(*character) != kind)
        .map_or(text.len(), |(offset, _)| index + offset);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_characters() {
        let text = "let foo_bar = żółć(👨‍👩‍👧);";
        assert_eq!(next_word(text, 0), 3);
        assert_eq!(next_word(text, 3), 11);
        assert_eq!(previous_word(text, 11), 4);
        assert_eq!(&text[word_at(text, 6)], "foo_bar");
        assert_eq!(&text[word_at(text, 11)], "foo_bar");
        let family = text.find('👨').expect("present");
        let end = next_boundary(text, family);
        assert_eq!(&text[end..], ");");
        assert_eq!(previous_boundary(text, end), family);
        assert_eq!(word_at("", 0), 0..0);
    }
}

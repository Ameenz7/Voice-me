//! Splits a script into pieces the engine accepts: each call takes a limited amount of text,
//! and each sentence at most 30 seconds of speech.
use std::ops::Range;

const MAX_PIECE: usize = 900;
const MAX_PIECE_DENSE: usize = 240;
const MAX_SENTENCE: usize = 260;
const MAX_SENTENCE_DENSE: usize = 70;

#[derive(Debug, PartialEq)]
pub struct Piece {
    /// Bytes of the original script.
    pub range: Range<usize>,
    /// A pause belongs after this piece, because its paragraph ends here.
    pub paragraph_end: bool,
}

/// Chinese and Japanese carry far more speech per character.
fn is_dense(text: &str) -> bool {
    let (dense, all) = text.chars().filter(|c| c.is_alphanumeric()).fold((0, 0), |(d, n), c| {
        (
            d + matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF) as usize,
            n + 1,
        )
    });
    dense * 2 > all
}

fn trimmed(text: &str, range: Range<usize>) -> Range<usize> {
    let part = &text[range.clone()];
    let start = range.start + (part.len() - part.trim_start().len());
    start..(start + part.trim().len())
}

/// Sentence ranges, with sentences that are too long cut at a comma or a space.
fn sentences(text: &str, range: Range<usize>, max: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut count) = (range.start, 0);
    let (mut soft, mut space) = (None, None);
    let mut chars = text[range.clone()].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = range.start + i + c.len_utf8();
        count += 1;
        let next_is_space = chars.peek().is_none_or(|(_, n)| n.is_whitespace());
        if matches!(c, '。' | '！' | '？') || (matches!(c, '.' | '!' | '?' | '…') && next_is_space)
        {
            out.push(start..end);
            (start, count, soft, space) = (end, 0, None, None);
            continue;
        }
        if matches!(c, '，' | '、' | '；') || (matches!(c, ',' | ';' | ':') && next_is_space) {
            soft = Some(end);
        } else if c.is_whitespace() {
            space = Some(end);
        }
        if count >= max {
            let cut = soft.or(space).unwrap_or(end);
            out.push(start..cut);
            start = cut;
            count = text[cut..end].chars().count();
            (soft, space) = (None, None);
        }
    }
    if start < range.end {
        out.push(start..range.end);
    }
    out.into_iter().map(|r| trimmed(text, r)).filter(|r| speakable(&text[r.clone()])).collect()
}

fn speakable(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

pub fn split(text: &str) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let line_range = offset..offset + line.len();
        offset += line.len();
        let dense = is_dense(line);
        let (max_sentence, max_piece) =
            if dense { (MAX_SENTENCE_DENSE, MAX_PIECE_DENSE) } else { (MAX_SENTENCE, MAX_PIECE) };
        let first = pieces.len();
        for sentence in sentences(text, line_range, max_sentence) {
            // A cut inside a sentence has no full stop, so the engine would join it to the next one.
            let closed =
                |r: &Range<usize>| text[r.clone()].ends_with(['.', '!', '?', '。', '！', '？']);
            if pieces.len() > first
                && let Some(last) = pieces.last_mut()
                && closed(&last.range)
                && text[last.range.start..sentence.end].chars().count() <= max_piece
            {
                last.range.end = sentence.end;
            } else {
                pieces.push(Piece { range: sentence, paragraph_end: false });
            }
        }
        if pieces.len() > first {
            pieces.last_mut().unwrap().paragraph_end = true;
        }
    }
    if let Some(last) = pieces.last_mut() {
        last.paragraph_end = false;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<&str> {
        split(text).into_iter().map(|p| &text[p.range]).collect()
    }

    #[test]
    fn keeps_short_text_whole() {
        assert_eq!(parts("  Hello there. How are you?  "), ["Hello there. How are you?"]);
    }

    #[test]
    fn splits_paragraphs_and_marks_pauses() {
        let pieces = split("One.\n\nTwo.\n...\n");
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].paragraph_end && !pieces[1].paragraph_end);
    }

    #[test]
    fn nothing_to_say_gives_nothing() {
        assert!(split(" \n ... \n").is_empty());
    }

    #[test]
    fn long_text_loses_no_words_and_respects_limits() {
        let text = "This sentence is one of many, and it keeps going for a while. ".repeat(80)
            + &"word ".repeat(300);
        let joined = parts(&text).join(" ");
        assert_eq!(joined.split_whitespace().count(), text.split_whitespace().count());
        assert!(parts(&text).iter().all(|p| p.chars().count() <= MAX_PIECE));
    }

    #[test]
    fn cuts_text_without_spaces_on_character_boundaries() {
        let text = "原子如此微小以至于这句话末尾的句号处可以".repeat(20);
        assert_eq!(parts(&text).concat(), text);
        assert!(parts(&text).iter().all(|p| p.chars().count() <= MAX_SENTENCE_DENSE));
    }
}

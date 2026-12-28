use std::ops::Range;

pub fn in_all(languages: &[Vec<Range<usize>>]) -> Vec<Range<usize>> {
    let Some((first, others)) = languages.split_first() else {
        return Vec::new();
    };
    let overlap = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let everywhere = |error: &&Range<usize>| {
        let mut others = others.iter();
        others.all(|errors| errors.iter().any(|other| overlap(error, other)))
    };
    first.iter().filter(everywhere).cloned().collect()
}

pub fn carry(
    errors: &[Range<usize>],
    start: usize,
    old_end: usize,
    new_end: usize,
) -> Vec<Range<usize>> {
    let moved = |error: &Range<usize>| {
        if error.end < start {
            Some(error.clone())
        } else if error.start > old_end {
            Some(error.start - old_end + new_end..error.end - old_end + new_end)
        } else {
            None
        }
    };
    errors.iter().filter_map(moved).collect()
}

pub fn to_bytes(text: &str, units: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut places = Vec::new();
    for (at, char) in text.char_indices() {
        places.extend(std::iter::repeat_n(at, char.len_utf16()));
    }
    places.push(text.len());
    let byte = |unit: usize| places.get(unit).copied().unwrap_or(text.len());
    let bytes = |range: &Range<usize>| byte(range.start)..byte(range.end);
    units.iter().map(bytes).collect()
}

pub fn take_turns(languages: Vec<Vec<String>>, count: usize) -> Vec<String> {
    let mut merged = Vec::new();
    let longest = languages.iter().map(Vec::len).max().unwrap_or(0);
    for place in 0..longest {
        for suggestion in languages.iter().filter_map(|list| list.get(place)) {
            if !merged.contains(suggestion) {
                merged.push(suggestion.clone());
            }
        }
    }
    merged.truncate(count);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_wrong_only_if_it_is_wrong_in_every_language() {
        let english = vec![0..3, 4..7, 10..14, 16..19];
        let german = vec![8..9, 10..14, 16..19];
        assert_eq!(in_all(&[english.clone(), german]), [10..14, 16..19]);
        assert_eq!(in_all(std::slice::from_ref(&english)), english);
        assert_eq!(in_all(&[english, Vec::new()]), []);
        assert_eq!(in_all(&[]), []);
    }

    #[test]
    fn errors_move_with_an_edit_and_the_edited_word_is_left_out() {
        let errors = [0..3, 5..9, 12..15];
        assert_eq!(carry(&errors, 6, 6, 8), [0..3, 14..17]);
        assert_eq!(carry(&errors, 3, 3, 4), [6..10, 13..16]);
        assert_eq!(carry(&errors, 4, 10, 4), [0..3, 6..9]);
    }

    #[test]
    fn units_become_bytes() {
        let text = "🎉 Grüße tset";
        assert_eq!(to_bytes(text, &[3..8, 9..13]), [5..12, 13..17]);
        assert_eq!(&text[13..17], "tset");
        assert_eq!(to_bytes(text, &[3..8, 9..99]), [5..12, 13..17]);
    }

    #[test]
    fn languages_take_turns_with_suggestions() {
        let list = |words: &[&str]| words.iter().map(|&word| word.to_owned()).collect();
        let lists = vec![list(&["test", "set", "tsetse"]), list(&["test", "Tset"])];
        assert_eq!(take_turns(lists, 3), ["test", "set", "Tset"]);
        assert!(take_turns(Vec::new(), 3).is_empty());
    }
}

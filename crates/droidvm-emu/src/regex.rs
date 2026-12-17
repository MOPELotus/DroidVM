//! Android 16 Pattern.java:1376–1420,3520–3534 and Matcher.java:1236–1249.
//! A zero-flag ASCII subset for framework patterns, using UTF-16 offsets.
use crate::strings::MAX_UNITS;
use std::iter::Peekable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    NonAscii,
    UnsupportedPattern,
    UnsupportedReplacement,
    TooLarge,
}

/// A sequence of nonempty character sets. Each atom consumes one code unit
/// or a greedy run of one or more matching units.
#[derive(Debug, Clone)]
pub struct AsciiPattern(Vec<Atom>);

#[derive(Debug, Clone, Copy)]
struct Atom {
    set: u128,
    repeat: bool,
}

fn escaped(c: u8) -> Result<u128, PatternError> {
    let predicate: fn(u8) -> bool = match c {
        b'w' => |b| b.is_ascii_alphanumeric() || b == b'_',
        b'd' => |b| b.is_ascii_digit(),
        b's' => |b| matches!(b, 9..=13 | 32),
        _ if c.is_ascii_punctuation() => return Ok(1 << c),
        _ => return Err(PatternError::UnsupportedPattern),
    };
    Ok((0..128u8)
        .filter(|&b| predicate(b))
        .fold(0, |mask, b| mask | (1 << b)))
}

fn atom(src: &mut Peekable<impl Iterator<Item = u8>>) -> Result<Atom, PatternError> {
    let error = PatternError::UnsupportedPattern;
    let set = match src.next().ok_or(error)? {
        b'[' => {
            let mut bits = 0;
            loop {
                match src.next().ok_or(error)? {
                    b']' if bits != 0 => break,
                    b'\\' => bits |= escaped(src.next().ok_or(error)?)?,
                    b']' | b'[' | b'^' | b'-' | b'&' => return Err(error),
                    c => bits |= 1 << c,
                }
            }
            bits
        }
        b'\\' => escaped(src.next().ok_or(error)?)?,
        c if b".+*?^$(){}]|".contains(&c) => return Err(error),
        c => 1 << c,
    };
    Ok(Atom {
        set,
        repeat: src.next_if_eq(&b'+').is_some(),
    })
}

fn ascii(value: &[u16]) -> Result<(), PatternError> {
    if value.len() > MAX_UNITS {
        return Err(PatternError::TooLarge);
    }
    if value.iter().any(|&c| c > 127) {
        return Err(PatternError::NonAscii);
    }
    Ok(())
}

impl AsciiPattern {
    /// Compile literals, positive character classes, escaped punctuation,
    /// ASCII word, digit and whitespace escapes, concatenation and greedy plus.
    pub fn compile(pattern: &[u16]) -> Result<Self, PatternError> {
        ascii(pattern)?;
        if pattern.is_empty() {
            return Err(PatternError::UnsupportedPattern);
        }
        let mut src = pattern.iter().map(|&c| c as u8).peekable();
        let mut atoms = Vec::new();
        while src.peek().is_some() {
            if atoms.len() == 4096 {
                return Err(PatternError::TooLarge);
            }
            atoms.push(atom(&mut src)?);
        }
        Ok(Self(atoms))
    }

    // At each position keep the first successful end for the current suffix.
    // For +, extending the run wins over proceeding to the next atom.
    // The two rows avoid recursive backtracking on overlapping classes.
    fn ends(&self, input: &[u16]) -> Result<Vec<u32>, PatternError> {
        let n = input.len();
        if n.saturating_mul(self.0.len()) > 32 * 1024 * 1024 {
            return Err(PatternError::TooLarge);
        }
        let mut next = (0..=n as u32).collect::<Vec<_>>();
        let mut row = vec![0; n + 1];
        for atom in self.0.iter().rev() {
            row[n] = 0;
            for i in (0..n).rev() {
                row[i] = if atom.set & (1 << input[i]) == 0 {
                    0
                } else if atom.repeat && row[i + 1] != 0 {
                    row[i + 1]
                } else {
                    next[i + 1]
                };
            }
            std::mem::swap(&mut next, &mut row);
        }
        Ok(next)
    }

    /// Replace non-overlapping matches. None preserves the original String
    /// identity if no match occurred. Group references are unsupported.
    pub fn replace_all(
        &self,
        input: &[u16],
        replacement: &[u16],
    ) -> Result<Option<Vec<u16>>, PatternError> {
        ascii(input)?;
        ascii(replacement)?;
        if replacement.iter().any(|&c| c == 36 || c == 92) {
            return Err(PatternError::UnsupportedReplacement);
        }
        if input.len() < self.0.len() {
            return Ok(None);
        }
        let ends = self.ends(input)?;
        let mut output = Vec::new();
        let mut last = 0;
        for (i, &end) in ends[..input.len()].iter().enumerate() {
            if i < last || end == 0 {
                continue;
            }
            if output.len() + (i - last) + replacement.len() > MAX_UNITS {
                return Err(PatternError::TooLarge);
            }
            output.extend_from_slice(&input[last..i]);
            output.extend_from_slice(replacement);
            last = end as usize;
        }
        if last == 0 {
            return Ok(None);
        }
        if output.len() + (input.len() - last) > MAX_UNITS {
            return Err(PatternError::TooLarge);
        }
        output.extend_from_slice(&input[last..]);
        Ok(Some(output))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }
    fn replace(pattern: &str, input: &str, replacement: &str) -> Option<String> {
        AsciiPattern::compile(&u(pattern))
            .unwrap()
            .replace_all(&u(input), &u(replacement))
            .unwrap()
            .map(|s| String::from_utf16(&s).unwrap())
    }
    #[test]
    fn replaces_multiple_addresses_and_preserves_nonmatches() {
        let pattern = r"[\w\.\-]+@[\w\.\-]+";
        assert_eq!(
            replace(pattern, "/A.z-x@a.example/joe_2@a.db", "XX@YY").as_deref(),
            Some("/XX@YY/XX@YY")
        );
        assert_eq!(replace(pattern, "a@b@c", "X").as_deref(), Some("X@c"));
        assert_eq!(replace(pattern, "/db/@.x/a@/file", "XX@YY"), None);
    }
    #[test]
    fn repeats_backtrack_for_suffix_and_resume_after_each_match() {
        assert_eq!(replace(r"[ab]+ba", "aabbaaba", "X").as_deref(), Some("X"));
        assert_eq!(
            replace(r"\d+\s+\+", "x123 +34\t+!", "").as_deref(),
            Some("x!")
        );
        assert_eq!(replace("ab+", "abbabbx", "C").as_deref(), Some("CCx"));
        assert_eq!(replace("a+a+b", &"a".repeat(8192), "Z"), None);
    }
    #[test]
    fn unmodeled_syntax_and_unicode_fail_closed() {
        for pattern in [
            "", "a*", "a++", "[a-z]", "[^a]", "[", "\\", r"\p{L}", "a|b", "(x)", ".", "界",
        ] {
            assert!(AsciiPattern::compile(&u(pattern)).is_err(), "{pattern}");
        }
        let p = AsciiPattern::compile(&u(r"\w+")).unwrap();
        for input in [u("é"), vec![0xd800]] {
            assert_eq!(p.replace_all(&input, &[]), Err(PatternError::NonAscii));
        }
        assert_eq!(
            p.replace_all(&u("a"), &u("$1")),
            Err(PatternError::UnsupportedReplacement)
        );
    }
}

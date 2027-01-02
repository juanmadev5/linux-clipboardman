//! Recognizes credentials that were copied from an application that does not
//! mark them as secret. Only formats that are hard to mistake are included.

const PRIVATE_KEY_BEGIN: &str = "-----BEGIN ";
const PRIVATE_KEY_END: &str = "PRIVATE KEY";

/// Prefix of each kind of token, and the least characters that follow it.
const TOKENS: [(&str, usize); 17] = [
    ("ghp_", 36),
    ("gho_", 36),
    ("ghu_", 36),
    ("ghs_", 36),
    ("ghr_", 36),
    ("github_pat_", 40),
    ("glpat-", 20),
    ("sk-", 32),
    ("sk_live_", 20),
    ("rk_live_", 20),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 35),
    ("npm_", 36),
    ("hf_", 30),
];
const JWT_PREFIX: &str = "eyJ";
const JWT_PARTS: usize = 3;
const JWT_MIN_LENGTH: usize = 60;

pub fn is_sensitive(text: &str) -> bool {
    let text = text.trim();
    has_private_key(text) || is_token(text) || is_card_number(text)
}

fn has_private_key(text: &str) -> bool {
    text.lines().any(|line| {
        line.trim_start()
            .strip_prefix(PRIVATE_KEY_BEGIN)
            .is_some_and(|rest| rest.contains(PRIVATE_KEY_END))
    })
}

fn is_token(text: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    if !text.chars().all(is_plain) {
        return false;
    }
    let has_digit = text.bytes().any(|b| b.is_ascii_digit());
    let is_known = TOKENS.iter().any(|(prefix, length)| {
        text.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() >= *length)
    });
    let is_jwt = text.starts_with(JWT_PREFIX)
        && text.len() >= JWT_MIN_LENGTH
        && text.split('.').filter(|part| !part.is_empty()).count() == JWT_PARTS;
    (is_known && has_digit) || is_jwt
}

fn is_card_number(text: &str) -> bool {
    if !text
        .chars()
        .all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
    {
        return false;
    }
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    if digits.len() < 15 {
        return false;
    }
    let prefix = digits[..4].iter().fold(0, |number, d| number * 10 + d);
    let is_issuer = match digits.len() {
        15 => matches!(prefix / 100, 34 | 37),
        16 => {
            matches!(prefix, 4000..=4999 | 5100..=5599 | 2221..=2720 | 6011 | 6500..=6599)
        }
        _ => false,
    };
    is_issuer && passes_luhn(&digits)
}

fn passes_luhn(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(position, digit)| match position % 2 {
            0 => *digit,
            _ => digit * 2 / 10 + digit * 2 % 10,
        })
        .sum();
    sum.is_multiple_of(10)
}

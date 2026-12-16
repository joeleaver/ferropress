//! Closing quotes or primes: whether `7'` is seven feet or the end of a quotation.
//!
//! The text is cut at each opening quote into "sentences". In a sentence that an
//! opening quote began and that has no closing quote yet, a quote that ends a
//! quotation (see [`closes`]) is a closing-quote candidate; the candidates are then
//! settled against the primes: one candidate is the closing quote; of several, those
//! not after a digit close (or, when every one is after a digit, the last one before
//! a `.`, else the last one), and the rest after a digit are primes. Anywhere else a
//! quote after a digit is a prime and one that ends a quotation closes. A double
//! quote left over closes, whatever it follows.

use super::tokens::{Flag, Tok, closes};

/// Settle `quote` (`'` or `"`) into `prime` or `close` per sentence, sentences
/// beginning at each `open` marker.
pub(super) fn primes(toks: &[Tok], quote: char, prime: char, open: Flag, close: char) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    for (n, sentence) in toks.split(|t| *t == Tok::Flag(open)).enumerate() {
        if n > 0 {
            out.push(Tok::Flag(open));
        }
        out.extend(settle(sentence, n == 0, quote, prime, close));
    }
    out
}

/// One sentence; `first` is the text before any opening quote.
fn settle(s: &[Tok], first: bool, quote: char, prime: char, close: char) -> Vec<Tok> {
    if !s.iter().any(|t| t.is(quote)) {
        return s.to_vec();
    }
    let mut s = s.to_vec();
    let closed = s.contains(&Tok::Put(close));
    if !first && !closed {
        let candidates = mark_candidates(&mut s, quote);
        if candidates > 1 {
            several_candidates(&mut s, close);
            s = after_digit(&s, |t| t.is(quote), prime);
            s = after_digit(&s, |t| *t == Tok::Flag(Flag::PrimeOrQuote), prime);
            put_all(&mut s, Tok::Flag(Flag::PrimeOrQuote), close);
        } else if candidates == 1 {
            put_all(&mut s, Tok::Flag(Flag::PrimeOrQuote), close);
            s = after_digit(&s, |t| t.is(quote), prime);
        } else {
            s = after_digit(&s, |t| t.is(quote), prime);
        }
    } else {
        s = after_digit(&s, |t| t.is(quote), prime);
        let ends: Vec<bool> = (0..s.len()).map(|i| closes(s.get(i + 1))).collect();
        for (t, ends) in s.iter_mut().zip(ends) {
            if t.is(quote) && ends {
                *t = Tok::Put(close);
            }
        }
    }
    if quote == '"' {
        put_all(&mut s, Tok::C('"'), close);
    }
    s
}

/// Mark each quote that ends a quotation as a candidate; how many there are.
fn mark_candidates(s: &mut [Tok], quote: char) -> usize {
    let ends: Vec<bool> = (0..s.len()).map(|i| closes(s.get(i + 1))).collect();
    let mut n = 0;
    for (t, ends) in s.iter_mut().zip(ends) {
        if t.is(quote) && ends {
            *t = Tok::Flag(Flag::PrimeOrQuote);
            n += 1;
        }
    }
    n
}

/// Of several candidates, close those not after a digit; if every one is after a
/// digit, close just the last one before a `.`, or failing that the last one.
fn several_candidates(s: &mut [Tok], close: char) {
    let candidate = Tok::Flag(Flag::PrimeOrQuote);
    let not_after_digit: Vec<usize> = (0..s.len())
        .filter(|&i| s[i] == candidate && !(i > 0 && s[i - 1].is_digit()))
        .collect();
    for &i in &not_after_digit {
        s[i] = Tok::Put(close);
    }
    if not_after_digit.is_empty() {
        let last = (0..s.len())
            .rev()
            .find(|&i| s[i] == candidate && s.get(i + 1).is_some_and(|t| t.is('.')))
            .or_else(|| (0..s.len()).rev().find(|&i| s[i] == candidate));
        if let Some(i) = last {
            s[i] = Tok::Put(close);
        }
    }
}

/// Every token `is` picks that follows a digit becomes `prime`.
fn after_digit(s: &[Tok], is: impl Fn(&Tok) -> bool, prime: char) -> Vec<Tok> {
    let mut out = s.to_vec();
    for i in 1..s.len() {
        if is(&s[i]) && s[i - 1].is_digit() {
            out[i] = Tok::Put(prime);
        }
    }
    out
}

/// Replace every `from` with `Put(c)`.
fn put_all(s: &mut [Tok], from: Tok, c: char) {
    for t in s.iter_mut() {
        if *t == from {
            *t = Tok::Put(c);
        }
    }
}

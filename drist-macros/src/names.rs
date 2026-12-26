//! Names: the kebab case of identifiers, and identifiers that do not clash with the input.

use std::collections::HashSet;

use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use syn::Lifetime;

/// The identifier in lower case with dashes between its words.
///
/// Underscores separate words. Inside a word, a new word starts at an upper-case letter that
/// follows a lower-case letter or a digit, and at the last upper-case letter of a run that is
/// followed by a lower-case letter: `HTTPServer` is `http-server`, `V2Api` is `v2-api`.
pub(crate) fn kebab_case(identifier: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for part in identifier.split('_').filter(|part| !part.is_empty()) {
        let chars: Vec<char> = part.chars().collect();
        let mut word = String::new();
        for (i, &c) in chars.iter().enumerate() {
            if i > 0 && c.is_uppercase() {
                let previous = chars[i - 1];
                let next_is_lower = chars.get(i + 1).is_some_and(|next| next.is_lowercase());
                let after_lower_or_digit = previous.is_lowercase() || previous.is_numeric();
                let ends_a_run = previous.is_uppercase() && next_is_lower;
                if after_lower_or_digit || ends_a_run {
                    words.push(std::mem::take(&mut word));
                }
            }
            word.extend(c.to_lowercase());
        }
        words.push(word);
    }
    words.join("-")
}

/// The identifiers that occur anywhere in the tokens, lifetimes included (without the quote).
pub(crate) fn identifiers(tokens: TokenStream) -> HashSet<String> {
    let mut out = HashSet::new();
    collect(tokens, &mut out);
    out
}

fn collect(tokens: TokenStream, out: &mut HashSet<String>) {
    for token in tokens {
        match token {
            TokenTree::Ident(ident) => {
                out.insert(ident.to_string());
            }
            TokenTree::Group(group) => collect(group.stream(), out),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// `base`, or `base` with the smallest number appended that makes it not taken; the result is
/// taken from then on.
fn fresh(base: &str, taken: &mut HashSet<String>) -> String {
    let name = if taken.contains(base) {
        (1u32..)
            .map(|n| format!("{base}{n}"))
            .find(|candidate| !taken.contains(candidate))
            .expect("invariant: the numbered names are unbounded and only finitely many are taken")
    } else {
        base.to_string()
    };
    taken.insert(name.clone());
    name
}

/// A type parameter whose name is not taken.
pub(crate) fn fresh_ident(base: &str, taken: &mut HashSet<String>) -> Ident {
    Ident::new(&fresh(base, taken), Span::call_site())
}

/// A lifetime whose name (without the quote) is not taken.
pub(crate) fn fresh_lifetime(base: &str, taken: &mut HashSet<String>) -> Lifetime {
    Lifetime::new(&format!("'{}", fresh(base, taken)), Span::call_site())
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    #[test]
    fn kebab_case_splits_words_as_documented() {
        let cases = [
            ("Repo", "repo"),
            ("OutsideWorld", "outside-world"),
            ("HTTPServer", "http-server"),
            ("V2Api", "v2-api"),
            ("IOError", "io-error"),
            ("ABC", "abc"),
            ("Api2", "api2"),
            ("Repo2Go", "repo2-go"),
            ("already_snake", "already-snake"),
            ("Mixed_CaseName", "mixed-case-name"),
            ("SCREAMING_CASE", "screaming-case"),
            ("_Leading", "leading"),
            ("x", "x"),
            ("aB", "a-b"),
            ("Ünïcode", "ünïcode"),
        ];
        for (identifier, expected) in cases {
            assert_eq!(kebab_case(identifier), expected, "{identifier}");
        }
    }

    #[test]
    fn fresh_names_avoid_every_identifier_of_the_input() {
        let mut taken = identifiers(quote!(
            trait A<__T, '__x> {
                fn f(__T1: u8);
            }
        ));
        assert_eq!(fresh_ident("__T", &mut taken).to_string(), "__T2");
        assert_eq!(fresh_lifetime("__x", &mut taken).to_string(), "'__x1");
        assert_eq!(fresh_lifetime("__a", &mut taken).to_string(), "'__a");
        assert_eq!(fresh_lifetime("__a", &mut taken).to_string(), "'__a1");
    }
}

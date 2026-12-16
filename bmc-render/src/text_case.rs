// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! A paragraph's spans in the letter case they ask for,
//! cased before measuring so the layout holds the text that is drawn.

use bmc_intl::Intl;
use bmc_ui::{Span, TextTransform};

/// A span's own case applies to that span alone.
/// Otherwise the paragraph's upper or lower case reaches every span,
/// and its first letter only the first span that [holds one](bmc_intl::holds_first_letter).
/// Each comes back with no case of its own, its letters already as drawn.
pub(crate) fn cased_spans(spans: &[Span], paragraph: TextTransform, intl: &Intl) -> Vec<Span> {
    let mut first_letter_ahead = paragraph == TextTransform::FirstLetter;
    spans
        .iter()
        .map(|span| {
            let starts_paragraph = first_letter_ahead && bmc_intl::holds_first_letter(&span.text);
            first_letter_ahead &= !starts_paragraph;
            let inherited = match paragraph {
                TextTransform::FirstLetter if starts_paragraph => TextTransform::FirstLetter,
                TextTransform::FirstLetter | TextTransform::None => TextTransform::None,
                whole @ (TextTransform::Uppercase | TextTransform::Lowercase) => whole,
            };
            let text = intl
                .cased(&span.text, span.text_transform.unwrap_or(inherited))
                .into_owned();
            Span {
                text,
                text_transform: None,
                ..*span
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use bmc_intl::{Intl, Language, Translations};
    use bmc_ui::typography::BLACK_STAR;
    use bmc_ui::{Span, TextTransform};

    use super::cased_spans;

    fn english() -> Intl {
        Translations::load(&[]).0.formatter(Language::EN_GB)
    }

    fn span(text: &str, text_transform: Option<TextTransform>) -> Span {
        Span {
            text_transform,
            ..Span::plain(text)
        }
    }

    fn texts(spans: &[Span]) -> Vec<&str> {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn a_paragraphs_first_letter_is_the_first_span_with_a_letter_in_it() {
        let spans = [span(" ", None), span("wed", None), span(" dec", None)];
        let cased = cased_spans(&spans, TextTransform::FirstLetter, &english());
        assert_eq!(texts(&cased), [" ", "Wed", " dec"]);
    }

    #[test]
    fn a_paragraphs_first_letter_lands_in_spans_as_in_one_text() {
        const PRIVATE_USE: &str = "\u{e000}";
        let intl = english();
        for parts in [
            [BLACK_STAR, " wed"],
            ["24", ". prosince"],
            [PRIVATE_USE, " wed"],
            ["(", "wed)"],
            [" ", "wed"],
        ] {
            let spans = parts.map(|part| span(part, None));
            let cased = cased_spans(&spans, TextTransform::FirstLetter, &intl);
            let whole = parts.concat();
            assert_eq!(
                texts(&cased).concat(),
                intl.cased(&whole, TextTransform::FirstLetter),
                "a symbol, number or private-use character heading its own span takes the first letter's place, \
                 and a bracket or space leaves it, as in one text: {parts:?}"
            );
        }
    }

    #[test]
    fn a_paragraphs_capitals_reach_every_span_but_one_that_sets_its_own() {
        let spans = [
            span("no ", None),
            span("signal", None),
            span(" (wi-fi)", Some(TextTransform::None)),
        ];
        let cased = cased_spans(&spans, TextTransform::Uppercase, &english());
        assert_eq!(texts(&cased), ["NO ", "SIGNAL", " (wi-fi)"]);
    }

    #[test]
    fn a_paragraphs_lower_case_reaches_every_span() {
        let spans = [span("NO ", None), span("SIGNAL", None)];
        let cased = cased_spans(&spans, TextTransform::Lowercase, &english());
        assert_eq!(texts(&cased), ["no ", "signal"]);
    }

    #[test]
    fn a_span_cased_on_its_own_inside_a_plain_paragraph() {
        let spans = [
            span("9:41", None),
            span(" pm", Some(TextTransform::Uppercase)),
        ];
        let cased = cased_spans(&spans, TextTransform::None, &english());
        assert_eq!(texts(&cased), ["9:41", " PM"]);
    }

    #[test]
    fn a_cased_span_asks_for_no_case_of_its_own() {
        let spans = [
            span("pm", Some(TextTransform::Uppercase)),
            span("9:41", None),
        ];
        let cased = cased_spans(&spans, TextTransform::Uppercase, &english());
        assert!(
            cased.iter().all(|span| span.text_transform.is_none()),
            "a renderer resolving them over the paragraph must not case them again: {cased:?}"
        );
    }
}

---
name: bmc-ui-copy
description: Use when adding, changing or moving any user-facing text — on the device, in the web app, or in a data crate such as a schema or a wire protocol. Covers where a message is declared (`format_message!` or `formatMessage` at the use site, a lazy `Message` where there is no formatter), what the translator's description must say, the ICU MessageFormat traps the gates refuse, how values and numbers enter a message, and the extract → translate → verify round trip. Triggers on "add a label", "reword", "translate", "new message", "this string is English", "`default_message`", "`defaultMessage`", or any literal a person will read on the device or the web.
---

# User-facing copy

Every sentence a person reads is an ICU MessageFormat message in English, declared in code and extracted into a
translator file in a language pack, which the device reads at run time. English is the source; there is no `en` catalog.
The rules below are what the gates enforce and what they cannot.

## Where a message is declared

**A Rust crate that holds a formatter words its copy inline**, with `bmc_intl::format_message!` where the text is used:

```rust
let title = format_message!(
    intl,
    default_message: "Connect to {ssid}",
    description: "Setup screen title; ssid is the Wi-Fi network's name",
    values: { ssid: network.ssid() },
);
```

The pattern, its description and its values sit together. Always give values in the `values: { name: value }` form: only
that form checks the placeholders against the English at compile time, and `no-unchecked-message-values` refuses a
`values: some_map` that would skip the check. A `format_message!` with one caller is written at that site; a function
exists only for shared words or for an enum mapping (one sentence per variant). The `no-message-descriptor` rule refuses
a hoisted `message_descriptor!` whose message takes an argument or a tag, and `no-format-message-in-macro` refuses a
`format_message!` nested in another macro (`vec![…]`, `assert!(…)`), which the extractor cannot see into: bind it to a
local first.

**An error the web shows is worded with the request's language.** Under `bmc/src/web`, a gRPC status, a field violation
and a widget upload refusal take their text from `format_message!` with the `intl` the request asked for
(`grpc::intl::intl(&ctx)`, or `intl_from_headers` where there is no context). Technical detail goes to the log, not the
message. `no-english-status` refuses one built from a literal, `format!`, `.to_string()` or a constant, so pass worded
text as it is, not through `.to_string()`.

**An argument-free message may be a constant**, a `bmc_intl::message_descriptor!` worded with `bmc_intl::format_lazy`.
Name it for the place it is drawn rather than for what it is: `TITLE` says nothing of where it appears. Declare it in
the module that draws it. Never reuse it in another context: one message has one description and one translation, and a
button and a title that read alike in English may not in another language, so the second place declares its own.

**A sentence is one message, never halves laid side by side.** Two messages fix their order, and a language that wants
it the other way cannot follow. A stretch drawn differently, such as a bold gesture, is a `<b>…</b>` tag in that one
message: `values: { b: bmc_intl::bold }`, then `bmc_intl::runs` splits the text into the plain and bold runs a paragraph
draws as spans. The description says the tag may move.

Hold the formatter, never build one per render: `bmc_intl::Localized` keeps one for the surface's language and says when
it changes; code answering many callers takes `bmc_intl::shared_formatter`.

**A crate with no formatter — a schema, a wire protocol — declares its copy as a lazy message** with
`bmc_intl_message::message_descriptor!`, next to the data it names, and the edge that knows the language words it with
`bmc_intl::format_lazy`:

```rust
// in the schema crate, no formatter anywhere near
pub name: Message = message_descriptor!(
    default_message: "Braiins Pool",
    description: "Credential type name; the product name",
);

// at the edge, which knows the language
name: format_lazy(intl, &t.name),
```

A lazy message carries **no arguments**: values can only be checked where they exist, so text that needs values is a
`format_message!` where the values are, taking the lazy label as one of them. `Message` is neither `Display` nor
`Into<String>`; it cannot become a string without a language.

**The web** calls `formatMessage({ defaultMessage, description }, values)` or `<FormattedMessage>` where the text is
rendered. `no-define-messages-ts` refuses a `defineMessages` table. Copy that belongs to data (a step list, a table of
options) stays beside the data as a function taking `formatMessage`; keep the parameter named `formatMessage`, the call
the extractor collects.

## The description

It is for the translator, who sees the English and nothing else. Say where the text appears, what it is (a title, a
button, a one-line status), what any placeholder holds and in what form (`ago is a relative time such as 7m ago`), and
when a word is a product name. Short words that translate differently by context ("Off", "None", "Time") need one. Two
messages with the same English and description are one entry. The id is a hash of the English and the description, so
changing either changes the id; `intl extract` recovers the translation by identical English when exactly one prior
entry has it.

## Values and numbers

Numbers, dates and durations are formatted with the device's preference-aware helpers first and enter the message as
values; the ICU `{n, number}` and `{d, date}` styles are not used. The Rust runtime prints a plain integer argument
ungrouped (`{millis}` with `1234` is `1234`), and so does the web for a simple argument.

### Figures in widgets

- A rate in money — dollars per petahash and day, satoshis per terahash and day — is one composed unit: `Unit::Measure`,
  the currency code an own part placed like `digital-bit`, per its divisors, as `Hashvalue::figure` builds it. It reads
  `56.20 USD/PH/d`, never the money parted from what it is per (`USD 56.20/PH/d`).
- Before choosing how to build a figure, look for an SDK type that already writes that kind of value (`Money`,
  `Hashrate`, `Hashvalue`, `Ratio`…) and copy its construction.

## ICU traps the gates refuse

- `#` in a plural or selectordinal branch is the count through the locale's number formatter, grouped ("1,234"). Write
  `{count}`. `no-hash-in-plural` (Rust and web) and `intl verify` over translations.
- An ASCII apostrophe before `{` quotes the argument out of the message: `'{state}'` renders the braces. Reword or use a
  typographic quote. `no-quoted-argument`.
- A newline, tab or doubled space in a default message is collapsed before hashing. A deliberate line break is an
  argument the translation places: `{br}` with `"\n"`. `no-whitespace-run-in-message`.
- A missing or extra argument in a `format_message!` fails to compile; in a translation, `intl verify` refuses it.
- Broken ICU in a translator file fails `intl verify` naming the file and the entry. A device leaves the entry out and
  reports it; `just intl::check-packs <roots>` shows a pack author the same report.

## The round trip

1. Declare or change the message in code.
2. `just intl::extract [host|web]` rewrites the surface's translator file in every shipped pack,
   `assets/intl/profile-languages/<key>/system.json` for the host and `web.json` for the web: new entries with
   `"translation": null`, gone entries dropped, `source` and `description` refreshed. Ids of untouched messages survive.
   A language is added by adding its pack: the directory named by `bmc_intl::pack_language` (`zh` for Simplified
   Chinese, never `zh-Hans`; the load report names the spelling when it skips another), its CLDR data from
   `just intl::pack-data <dir>`, and empty translator files. `pack-data` also writes `LICENSE-unicode`, the notice the
   CLDR data ships with, and `cldr.markers`, which names that data so that a device can refuse a pack lacking some,
   while the flag's licence goes in a `LICENSE` of the pack's own. A regional pack (`zh-SG`) holds every entry, as
   `extract` writes it, but fills only what differs from its parent (`zh`): a `null` there shows the parent's text. Its
   CLDR data, unit patterns, name and flags are its own. `extract` also writes the `en-XA` pseudo-locale's pack in
   `assets/intl/pseudo/en-XA/` whole, every entry respelled. Its CLDR data is English's, which `just intl::cldr-data`
   copies in.
3. Fill the `null`s. Reuse the terms the files already use; leave product names as they are; match the register of
   neighbouring entries. One you cannot fill stays `null` and fails nothing: it shows the parent pack's text, if any,
   else the English. `just intl::untranslated` lists every one that reaches English, and the merge request's
   `intl-untranslated` job lists those newly waiting on the branch.
4. `just intl::verify` — every surface must pass. It runs in `just validate` and CI.
5. Never write a test that asserts one of your own translations; assert the English default only. Language coverage is
   the tooling's job.
6. Before review, `just intl::sweep [--url URL]` renders the overlays, every widget recipe and the web UI at `URL` in
   the `en-XA` pseudo-locale, whose pack the gallery and `just fe::serve` load and a device gets from
   `deck deploy --packages language-en-xa`, under `.tmp/intl-sweep/`. `just intl::extract` respells its catalogs from
   the extraction. A message that went through the pipeline reads bracketed and accented there. Plain English is copy
   that did not, except for two things en-XA leaves as they are: data such as a network name, and what CLDR formats,
   such as a number, a unit or a relative time (`5 hours ago`). It starts no server: give it the URL of one already
   running.

## What a review looks for

- Copy declared where it is used, or lazily where the data is — never mapped at an edge.
- A description a translator could act on without opening the code.
- Values formatted by the device's preference before they enter the pattern, and no `#`; a count through
  `{n, plural, …}`, never `{n} days`; a value with its unit as one message, `{amount} BTC`.
- A reason or caption crossing an API is a whole sentence, a message where it is made, never a fragment the other end
  frames (`Restart: {caption}`); a label formatted outside render does not follow a language change.
- Every new entry translated, or left `null` on purpose; `intl verify` green, and the ast-grep scan clean.

// AUTO-GENERATED FROM ../manifest.json by `bmc-widget-codegen` v0.1.0.
// Do not edit by hand. Run `just wasm::gen <widget>` after changing the manifest.

#![allow(
    dead_code,
    reason = "fields are widget-specific; not every key is used by every render path"
)]

use bmc_wasm_sdk::params as snapshot;
use bmc_wasm_sdk::params::typed::ParamRead;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigitColor {
    White,
    Orange,
    Red,
    Green,
    Cyan,
}
impl DigitColor {
    /// Every variant, in manifest-declaration order. Useful when a widget
    /// wants to render a "pick one" UI or audit the enum exhaustively.
    pub const ALL: &'static [Self] = &[
        Self::White,
        Self::Orange,
        Self::Red,
        Self::Green,
        Self::Cyan,
    ];
    /// Manifest wire value for this variant.
    #[must_use]
    pub fn as_manifest_value(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Orange => "orange",
            Self::Red => "red",
            Self::Green => "green",
            Self::Cyan => "cyan",
        }
    }
    /// Human-readable label declared in the manifest's `enum_values`.
    #[must_use]
    pub fn as_manifest_label(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Green => "Green",
            Self::Cyan => "Cyan",
        }
    }
    #[must_use]
    pub fn from_manifest_value(s: &str) -> Option<Self> {
        match s {
            "white" => Some(Self::White),
            "orange" => Some(Self::Orange),
            "red" => Some(Self::Red),
            "green" => Some(Self::Green),
            "cyan" => Some(Self::Cyan),
            _ => None,
        }
    }
}
bmc_wasm_sdk::impl_manifest_str_enum!(DigitColor);
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    pub blink_separator: bool,
    pub digit_color: DigitColor,
    pub show_seconds: bool,
    pub timezone_override: Option<String>,
}
impl Params {
    /// Materialise a typed snapshot from a dynamic [`snapshot::Params`].
    #[must_use]
    pub fn from_snapshot(snap: &snapshot::Params) -> Self {
        Self {
            blink_separator: <bool as ParamRead>::read_required(snap, "blink_separator"),
            digit_color: <DigitColor as ParamRead>::read_required(snap, "digit_color"),
            show_seconds: <bool as ParamRead>::read_required(snap, "show_seconds"),
            timezone_override: <String as ParamRead>::read_optional(snap, "timezone_override"),
        }
    }
    /// Latest typed snapshot delivered for this widget instance.
    /// Cached per-thread; only re-parses when `snapshot::version()` changes
    /// since the last call.
    #[must_use]
    pub fn current() -> Self {
        thread_local! {
            static CACHE : core::cell::RefCell < Option < (u64, Params) >> = const {
            core::cell::RefCell::new(None) };
        }
        let v = snapshot::version();
        CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if let Some((cv, ref params)) = *cache
                && cv == v
            {
                return params.clone();
            }
            let fresh = Self::from_snapshot(&snapshot::current());
            *cache = Some((v, fresh.clone()));
            fresh
        })
    }
    /// Snapshot delivered immediately before [`current`]; `None` until at
    /// least one update has been observed (i.e. during `init` and the
    /// first `render`).
    #[must_use]
    pub fn previous() -> Option<Self> {
        let prev = snapshot::previous();
        if prev.is_empty() {
            None
        } else {
            Some(Self::from_snapshot(&prev))
        }
    }
    /// Manifest keys whose value differs between `self` and `other`.
    ///
    /// Intended for `on_params_update` diffing — pass `current()` and the
    /// inside-hook value of `previous()` to get the set of keys to react
    /// to. Field-by-field `PartialEq`; emitted in struct-field order so
    /// the result is deterministic.
    #[must_use]
    pub fn changed_keys(&self, other: &Self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.blink_separator != other.blink_separator {
            out.push("blink_separator");
        }
        if self.digit_color != other.digit_color {
            out.push("digit_color");
        }
        if self.show_seconds != other.show_seconds {
            out.push("show_seconds");
        }
        if self.timezone_override != other.timezone_override {
            out.push("timezone_override");
        }
        out
    }
}

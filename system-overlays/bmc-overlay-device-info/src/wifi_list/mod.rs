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

//! The networks the Wi-Fi picker offers, in the order it offers them,
//! and the pages it shows them on.

use std::collections::HashMap;
use std::num::NonZeroUsize;

use bmc_system_overlay::WifiScanEntry;

/// A scan as the picker lists it: each name and lock state once, at its strongest signal,
/// strongest first and then by name, without the device's own setup network.
///
/// A name broadcast by several access points is one choice to the user,
/// and picking it picks the strongest entry, the one the row describes.
/// An open network never stands in for a secured one of the same name:
/// its row would drop the lock, and a tap would join it without a password.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiList(Vec<WifiScanEntry>);

impl WifiList {
    #[must_use]
    pub fn new(scan: impl IntoIterator<Item = WifiScanEntry>, setup_ssid: Option<&str>) -> Self {
        let mut strongest: HashMap<(String, bool), WifiScanEntry> = HashMap::new();
        for network in scan {
            if Some(network.ssid.as_str()) == setup_ssid {
                continue;
            }
            let row = (network.ssid.clone(), network.secured);
            match strongest.get(&row) {
                Some(kept) if kept.signal_dbm >= network.signal_dbm => {}
                Some(_) | None => {
                    strongest.insert(row, network);
                }
            }
        }
        let mut networks: Vec<WifiScanEntry> = strongest.into_values().collect();
        networks.sort_by(|a, b| {
            b.signal_dbm
                .cmp(&a.signal_dbm)
                .then_with(|| a.ssid.cmp(&b.ssid))
                .then_with(|| b.secured.cmp(&a.secured))
        });
        Self(networks)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Page `index` of `rows` networks each, the last one if `index` runs past it:
    /// a list that shrinks under the user never leaves them on an empty page.
    #[must_use]
    pub fn page(&self, index: usize, rows: NonZeroUsize) -> Page<'_> {
        let rows = rows.get();
        let count = self.0.len().div_ceil(rows).max(1);
        let index = index.min(count - 1);
        let start = index * rows;
        let end = (start + rows).min(self.0.len());
        Page {
            networks: &self.0[start..end],
            index,
            count,
        }
    }
}

/// The networks one page shows, and where it stands among the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page<'a> {
    pub networks: &'a [WifiScanEntry],
    pub index: usize,
    pub count: usize,
}

impl Page<'_> {
    /// The page before this one, if it is not the first.
    #[must_use]
    pub fn previous(&self) -> Option<usize> {
        self.index.checked_sub(1)
    }

    /// The page after this one, if it is not the last.
    #[must_use]
    pub fn next(&self) -> Option<usize> {
        Some(self.index + 1).filter(|next| *next < self.count)
    }
}

#[cfg(test)]
mod tests;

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

//! The clients associated with the access point, as `iwinfo` lists them.

use anyhow::{Result, bail};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::json;

use super::IWINFO_AP_MODE;
use crate::wifi::utils::CommandUtils;

/// Mode string `iwinfo` reports for an interface joined to a network as a station.
const IWINFO_STATION_MODE: &str = "Client";

/// Whether a radio `iwinfo` reports in `mode` lists clients of its own.
pub(crate) fn lists_clients(mode: &str) -> Result<bool> {
    match mode {
        IWINFO_AP_MODE => Ok(true),
        // A station's list holds the network it joined, which is no client.
        IWINFO_STATION_MODE => Ok(false),
        // Mid-reload the radio may answer `Unknown`, which says nothing either way.
        _ => bail!("a radio in mode {mode} is neither an AP nor a station"),
    }
}

#[derive(Deserialize)]
struct AssocList {
    results: Vec<IgnoredAny>,
}

/// Whether any client is associated with `device`.
pub(crate) async fn any_associated(device: &str) -> Result<bool> {
    let param = json!({ "device": device }).to_string();
    let output = CommandUtils::call_ubus_cmd(&["call", "iwinfo", "assoclist", &param]).await?;
    parse_any_associated(&output)
}

fn parse_any_associated(output: &str) -> Result<bool> {
    let list: AssocList = serde_json::from_str(output)?;
    Ok(!list.results.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_access_point_lists_its_clients() {
        assert!(lists_clients("Master").expect("BUG: an AP's mode is known"));
    }

    #[test]
    fn a_station_lists_no_clients() {
        assert!(
            !lists_clients("Client").expect("BUG: a station's mode is known"),
            "its list holds the network it joined"
        );
    }

    #[test]
    fn a_radio_in_an_unknown_mode_cannot_tell() {
        assert!(
            lists_clients("Unknown").is_err(),
            "a radio mid-reload must not read as having nobody on it"
        );
    }

    #[test]
    fn an_empty_list_has_nobody_associated() {
        let output = r#"{ "results": [ ] }"#;
        assert!(!parse_any_associated(output).expect("BUG: a well-formed reply parses"));
    }

    /// A phone joined to a Deck's setup AP,
    /// as `ubus call iwinfo assoclist` answered.
    #[test]
    fn a_listed_client_is_associated() {
        let output = r#"{
            "results": [
                {
                    "mac": "56:27:BD:58:68:82",
                    "signal": -42,
                    "signal_avg": -41,
                    "noise": 0,
                    "inactive": 4470,
                    "connected_time": 12,
                    "thr": 0,
                    "authorized": true,
                    "authenticated": true,
                    "preamble": "short",
                    "wme": true,
                    "mfp": false,
                    "tdls": false,
                    "mesh llid": 0,
                    "mesh plid": 0,
                    "mesh plink": "",
                    "mesh local PS": "",
                    "mesh peer PS": "",
                    "mesh non-peer PS": "",
                    "rx": {
                        "drop_misc": 3, "packets": 752, "bytes": 62297,
                        "ht": false, "vht": false, "he": false, "mhz": 20, "rate": 24000
                    },
                    "tx": {
                        "failed": 0, "retries": 0, "packets": 801, "bytes": 1100692,
                        "ht": false, "vht": false, "he": false, "mhz": 20, "rate": 54000
                    }
                }
            ]
        }"#;
        assert!(parse_any_associated(output).expect("BUG: a captured reply parses"));
    }

    #[test]
    fn a_reply_without_a_list_is_an_error() {
        assert!(parse_any_associated(r#"{ "error": "No such device" }"#).is_err());
    }
}

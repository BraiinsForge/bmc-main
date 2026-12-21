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

//! Browse the device's signed widget catalogue and install its widgets,
//! install a widget package file the widget fetched, or uninstall an installed widget.
//!
//! The device asks its user before each install or uninstall, and one prompt shows at a time.
//! A request ends in one of these refusals:
//!
//! - [`WidgetInstallStatus::Busy`]: another prompt, upgrade or install is running.
//!   Ask again later; nothing is held against the widget.
//! - [`WidgetInstallStatus::Declined`]: the user refused, or did not answer within 10 seconds.
//!   One refusal blocks nothing, so the next request prompts at once.
//! - [`WidgetInstallStatus::Blocked`]: the user blocked this app from asking.
//!   The block covers every instance of the app, lasts an hour, and ends when the device restarts.
//!   A second request within a minute of a refusal offers the user that block,
//!   so ask again only after the user acts, never in a loop.
//!
//! An uninstall may also end in:
//!
//! - [`WidgetInstallStatus::Unavailable`]: the package is not an installed widget a user may remove.
//!   A system package, a package that is not installed and an unknown name all read the same, and show no prompt.
//! - [`WidgetInstallStatus::Failed`]: the user allowed it, but a scene or the package could not be changed.
//!   A failed scene change leaves everything as it was. The widget is off its scenes before the package goes,
//!   so a failed package removal leaves it off them, with the package still installed.
//! - [`WidgetInstallStatus::Busy`] may also come after the user allowed it,
//!   when an upgrade, an install or a scene edit holds the device meanwhile.
//!   It leaves everything as it was, so asking again is safe.
//!
//! Every request answers later, as system snapshot fields.
//! Read [`installable`] and [`latest_install`] in `on_system_update`,
//! or diff [`crate::system::current`] against [`crate::system::previous`] there.

pub use bmc_wasm_protocol::system::{WidgetInstallStatus, WidgetInstallView};

use crate::json::JsonDoc;

/// One widget the catalogue offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallableWidget {
    /// The name [`install`] takes.
    pub package: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub version: String,
    pub installed: bool,
}

/// Ask for the catalogue; the answer arrives as [`installable`].
/// `false` when the host has no store.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn request_list() -> bool {
    unsafe { wasm::host_store_list() != 0 }
}

/// Install `package` from the catalogue.
/// Returns the id [`latest_install`] reports under, `None` when the host has no store.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn install(package: &str) -> Option<u32> {
    let len = u32::try_from(package.len()).ok()?;
    let request_id = unsafe { wasm::host_store_install(package.as_ptr(), len) };
    (request_id != 0).then_some(request_id)
}

/// Install the widget package archive a fetch kept on the host
/// with [`crate::net::FetchRequest::host_body`], from within that fetch's callback.
/// The device shows the user the package's own name and says it is not from the catalogue;
/// a package that is installed already is refused.
/// Returns the id [`latest_install`] reports under,
/// `None` when the host has no store or refuses the body.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn install_fetched(body: &crate::net::FetchBodyRef<'_>) -> Option<u32> {
    let request_id = unsafe { wasm::host_store_install_fetched(body.request_id_wire()) };
    (request_id != 0).then_some(request_id)
}

/// Uninstall the installed widget `package`, as [`installable`] names it
/// (`installed` is `true`, which includes a widget installed from a package file):
/// the widget comes off every scene, then its package goes.
/// A fullscreen scene of it is removed, and a combined scene loses its instances and is removed once empty.
/// The widget's settings and credentials stay, so a later install finds them; there is no undo.
/// A widget may name its own package; it is then stopped before the last status.
/// Returns the id [`latest_install`] reports under, `None` when the host has no store.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn uninstall(package: &str) -> Option<u32> {
    let len = u32::try_from(package.len()).ok()?;
    let request_id = unsafe { wasm::host_store_uninstall(package.as_ptr(), len) };
    (request_id != 0).then_some(request_id)
}

/// The catalogue from the latest answer, `None` until one arrives.
#[must_use]
pub fn installable() -> Option<Vec<InstallableWidget>> {
    Some(parse(crate::system::current().installable_widgets()?))
}

/// The latest status of the latest install or uninstall.
#[must_use]
pub fn latest_install() -> Option<WidgetInstallView> {
    crate::system::current().widget_install()
}

fn parse(json: &str) -> Vec<InstallableWidget> {
    let doc = JsonDoc::parse(json.as_bytes());
    let count = doc.len("").unwrap_or(0);
    (0..count)
        .filter_map(|index| {
            let path = |name: &str| {
                let mut path = String::new();
                ufmt::uwrite!(&mut path, "/{}/{}", index, name)
                    .expect("BUG: String uWrite cannot fail");
                path
            };
            let field = |name: &str| doc.str(&path(name));
            Some(InstallableWidget {
                package: field("package")?,
                name: field("name").unwrap_or_default(),
                description: field("description").unwrap_or_default(),
                category: field("category").unwrap_or_default(),
                version: field("version").unwrap_or_default(),
                installed: doc.bool(&path("installed")).unwrap_or(false),
            })
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    #[link(wasm_import_module = "env")]
    unsafe extern "C" {
        pub(super) fn host_store_list() -> u32;
        pub(super) fn host_store_install(package_ptr: *const u8, package_len: u32) -> u32;
        pub(super) fn host_store_install_fetched(fetch_request_id: u32) -> u32;
        pub(super) fn host_store_uninstall(package_ptr: *const u8, package_len: u32) -> u32;
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_listed_widget_reads_back_with_its_fields() {
        let widgets = parse(
            r#"[{"package":"weather","name":"Weather","description":"Forecast",
                "category":"weather","version":"1.2.0","installed":true}]"#,
        );
        assert_eq!(
            widgets,
            vec![InstallableWidget {
                package: "weather".to_owned(),
                name: "Weather".to_owned(),
                description: "Forecast".to_owned(),
                category: "weather".to_owned(),
                version: "1.2.0".to_owned(),
                installed: true,
            }]
        );
    }

    #[test]
    fn an_entry_without_a_package_is_skipped() {
        assert_eq!(parse(r#"[{"name":"Nameless"}]"#), Vec::new());
    }
}

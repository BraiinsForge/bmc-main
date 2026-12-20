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

//! Wayland dispatch implementations for deck_widget.

use bmc::compositor::{InstanceId, WidgetInstanceKey};
use bmc_widget_protocol::server::{
    deck_widget_manager_v3::{self, DeckWidgetManagerV3},
    deck_widget_surface_v2::{self, DeckWidgetSurfaceV2},
};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    backend::{ClientId, ObjectId},
};

use super::conversions::{led_effect_from_protocol, led_scope_from_protocol};
use super::state::{DeckWidgetProtocolState, SurfaceDetach};

fn rgb_from_protocol(
    widget: &str,
    r: u32,
    g: u32,
    b: u32,
) -> Option<bmc_widget_protocol::RgbColor> {
    let (Ok(r), Ok(g), Ok(b)) = (u8::try_from(r), u8::try_from(g), u8::try_from(b)) else {
        tracing::warn!(%widget, r, g, b, "RGB component out of u8 range; dropping request");
        return None;
    };
    Some(bmc_widget_protocol::RgbColor { r, g, b })
}

/// The package archive in `fd`, refused unread past [`bmc_widget_protocol::MAX_PACKAGE_FILE_BYTES`].
fn read_package_file(
    fd: std::os::fd::OwnedFd,
    size: u32,
) -> std::io::Result<bmc_widget_protocol::PackageFile> {
    if size > bmc_widget_protocol::MAX_PACKAGE_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "a {size}-byte package file is over the {} bytes one request may carry",
                bmc_widget_protocol::MAX_PACKAGE_FILE_BYTES
            ),
        ));
    }
    bmc_widget_protocol::read_fd(fd, size).map(bmc_widget_protocol::PackageFile)
}

#[derive(Debug)]
pub struct WidgetManagerUserData;

#[derive(Debug, Clone)]
pub struct WidgetSurfaceUserData {
    pub instance_id: InstanceId,
}

pub trait DeckWidgetHandler {
    fn deck_widget_state(&mut self) -> &mut DeckWidgetProtocolState;

    fn drop_widget_render_state(&mut self, _instance_id: &InstanceId) {}

    fn forget_widget_lifecycle(&mut self, _instance_id: &InstanceId) {}

    fn detach_widget_surface(
        &mut self,
        instance_id: &InstanceId,
        client_id: &ClientId,
        protocol_surface_id: &ObjectId,
    ) {
        if let SurfaceDetach::Detached =
            self.deck_widget_state()
                .detach_surface(instance_id, client_id, protocol_surface_id)
        {
            self.drop_widget_render_state(instance_id);
            self.forget_widget_lifecycle(instance_id);
        }
    }

    fn attach_widget_surface(
        &mut self,
        instance_id: &InstanceId,
        wl_surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        protocol_surface: DeckWidgetSurfaceV2,
    ) -> Option<ClientId> {
        let new_client_id = protocol_surface.client().map(|client| client.id());
        let replaced =
            self.deck_widget_state()
                .attach_surface(instance_id, wl_surface, protocol_surface);
        if let Some(replaced) = replaced {
            self.drop_widget_render_state(instance_id);
            self.forget_widget_lifecycle(instance_id);
            return replaced
                .client_id
                .filter(|old_client_id| Some(old_client_id) != new_client_id.as_ref());
        }
        None
    }
}

impl<D> GlobalDispatch<DeckWidgetManagerV3, (), D> for DeckWidgetProtocolState
where
    D: GlobalDispatch<DeckWidgetManagerV3, (), D>
        + Dispatch<DeckWidgetManagerV3, WidgetManagerUserData, D>
        + DeckWidgetHandler
        + 'static,
{
    fn bind(
        _state: &mut D,
        _handle: &DisplayHandle,
        _client: &Client,
        resource: New<DeckWidgetManagerV3>,
        _global_data: &(),
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, WidgetManagerUserData);
    }
}

impl<D> Dispatch<DeckWidgetManagerV3, WidgetManagerUserData, D> for DeckWidgetProtocolState
where
    D: Dispatch<DeckWidgetManagerV3, WidgetManagerUserData, D>
        + Dispatch<DeckWidgetSurfaceV2, WidgetSurfaceUserData, D>
        + DeckWidgetHandler
        + 'static,
{
    fn request(
        state: &mut D,
        _client: &Client,
        resource: &DeckWidgetManagerV3,
        request: deck_widget_manager_v3::Request,
        _data: &WidgetManagerUserData,
        dhandle: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            deck_widget_manager_v3::Request::GetWidgetSurface {
                id,
                widget_instance_key,
                surface,
            } => {
                let Ok(key) = widget_instance_key.parse::<WidgetInstanceKey>() else {
                    resource.post_error(
                        deck_widget_manager_v3::Error::InvalidKey,
                        format!("noncanonical widget instance key {widget_instance_key:?}"),
                    );
                    return;
                };
                let protocol_state = state.deck_widget_state();
                let Some(instance_id) = protocol_state.accepting_instance_id(key).cloned() else {
                    resource.post_error(
                        deck_widget_manager_v3::Error::UnknownWidget,
                        format!("widget instance {key} is not accepting connections"),
                    );
                    return;
                };
                let widget_surface = data_init.init(
                    id,
                    WidgetSurfaceUserData {
                        instance_id: instance_id.clone(),
                    },
                );
                if let Some(replaced_client) =
                    state.attach_widget_surface(&instance_id, surface, widget_surface.clone())
                {
                    dhandle.backend_handle().kill_client(
                        replaced_client,
                        smithay::reexports::wayland_server::backend::DisconnectReason::ConnectionClosed,
                    );
                }
                state
                    .deck_widget_state()
                    .emit_initial_state(&instance_id, &widget_surface);
            }
            deck_widget_manager_v3::Request::Destroy => {}
            other => tracing::warn!("Ignoring unknown keyed widget manager request: {other:?}"),
        }
    }
}

impl<D> Dispatch<DeckWidgetSurfaceV2, WidgetSurfaceUserData, D> for DeckWidgetProtocolState
where
    D: Dispatch<DeckWidgetSurfaceV2, WidgetSurfaceUserData, D> + DeckWidgetHandler + 'static,
{
    #[expect(
        clippy::too_many_lines,
        reason = "single big match over the protocol surface; splitting per-arm helpers would add indirection without clarity"
    )]
    fn request(
        state: &mut D,
        client: &Client,
        resource: &DeckWidgetSurfaceV2,
        request: deck_widget_surface_v2::Request,
        data: &WidgetSurfaceUserData,
        _dhandle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let instance_id = data.instance_id.clone();
        let current_attachment = state.deck_widget_state().is_current_attachment(
            &instance_id,
            &client.id(),
            &resource.id(),
        );
        match request {
            deck_widget_surface_v2::Request::Destroy => {
                state.detach_widget_surface(&instance_id, &client.id(), &resource.id());
                tracing::info!("Widget surface destroyed for instance: {}", instance_id);
            }
            _ if !current_attachment => {
                tracing::debug!(
                    %instance_id,
                    client = ?client.id(),
                    surface = ?resource.id(),
                    "ignoring request from stale widget attachment"
                );
            }
            deck_widget_surface_v2::Request::PlaySound { sound } => {
                let protocol_state = state.deck_widget_state();
                tracing::debug!("Widget {} play_sound: {sound}", instance_id);
                protocol_state.add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::PlaySound { sound },
                );
            }
            deck_widget_surface_v2::Request::StopSound => {
                let protocol_state = state.deck_widget_state();
                tracing::debug!("Widget {} stop_sound", instance_id);
                protocol_state.add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::StopSound {},
                );
            }
            deck_widget_surface_v2::Request::LedTemporary {
                request_id,
                effect,
                r,
                g,
                b,
                period_ms,
                duration_ms,
                scope,
            } => {
                let Ok(effect) = effect.into_result() else {
                    tracing::warn!("Widget {} led_temporary: unknown effect", instance_id);
                    return;
                };
                let Ok(scope) = scope.into_result() else {
                    tracing::warn!("Widget {} led_temporary: unknown scope", instance_id);
                    return;
                };
                if request_id == bmc_widget_protocol::LED_REQUEST_ID_ALL {
                    tracing::warn!(
                        "Widget {} led_temporary: request_id 0 is reserved; ignoring",
                        instance_id
                    );
                    return;
                }
                let protocol_state = state.deck_widget_state();
                tracing::debug!(
                    "Widget {} led_temporary: req={request_id} effect={effect:?} rgb=({r},{g},{b}) period_ms={period_ms} duration_ms={duration_ms} scope={scope:?}",
                    instance_id
                );
                let Some(color) = rgb_from_protocol(&instance_id, r, g, b) else {
                    return;
                };
                protocol_state.add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::LedTemporary {
                        request_id,
                        effect: led_effect_from_protocol(effect),
                        color,
                        period_ms,
                        duration_ms,
                        scope: led_scope_from_protocol(scope),
                    },
                );
            }
            deck_widget_surface_v2::Request::LedEndless {
                request_id,
                effect,
                r,
                g,
                b,
                period_ms,
                scope,
            } => {
                let Ok(effect) = effect.into_result() else {
                    tracing::warn!("Widget {} led_endless: unknown effect", instance_id);
                    return;
                };
                let Ok(scope) = scope.into_result() else {
                    tracing::warn!("Widget {} led_endless: unknown scope", instance_id);
                    return;
                };
                if request_id == bmc_widget_protocol::LED_REQUEST_ID_ALL {
                    tracing::warn!(
                        "Widget {} led_endless: request_id 0 is reserved; ignoring",
                        instance_id
                    );
                    return;
                }
                let protocol_state = state.deck_widget_state();
                tracing::debug!(
                    "Widget {} led_endless: req={request_id} effect={effect:?} rgb=({r},{g},{b}) period_ms={period_ms} scope={scope:?}",
                    instance_id
                );
                let Some(color) = rgb_from_protocol(&instance_id, r, g, b) else {
                    return;
                };
                protocol_state.add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::LedEndless {
                        request_id,
                        effect: led_effect_from_protocol(effect),
                        color,
                        period_ms,
                        scope: led_scope_from_protocol(scope),
                    },
                );
            }
            deck_widget_surface_v2::Request::StopLed { request_id } => {
                let protocol_state = state.deck_widget_state();
                tracing::debug!("Widget {} stop_led: req={request_id}", instance_id);
                protocol_state.add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::StopLed { request_id },
                );
            }
            deck_widget_surface_v2::Request::ListInstallableWidgets => {
                tracing::debug!("Widget {} list_installable_widgets", instance_id);
                state.deck_widget_state().add_action(
                    instance_id,
                    bmc_widget_protocol::ActionPayload::ListInstallableWidgets {},
                );
            }
            deck_widget_surface_v2::Request::InstallWidget {
                request_id,
                package,
            } => {
                tracing::info!(
                    "Widget {} install_widget: req={request_id} package={package}",
                    instance_id
                );
                queue_package_request(
                    state.deck_widget_state(),
                    instance_id,
                    request_id,
                    bmc_widget_protocol::ActionPayload::InstallWidget {
                        request_id,
                        package,
                    },
                );
            }
            deck_widget_surface_v2::Request::InstallWidgetFile {
                request_id,
                fd,
                size,
            } => {
                tracing::info!(
                    "Widget {} install_widget_file: req={request_id} size={size}",
                    instance_id
                );
                let protocol_state = state.deck_widget_state();
                if !protocol_state.begin_file_install(&instance_id, request_id) {
                    tracing::warn!("refused a second package file from {instance_id} unread");
                    protocol_state.emit_widget_install_status(
                        &instance_id,
                        request_id,
                        bmc_widget_protocol::WidgetInstallStatus::Busy,
                    );
                    return;
                }
                match read_package_file(fd, size) {
                    Ok(package) => protocol_state.add_action(
                        instance_id,
                        bmc_widget_protocol::ActionPayload::InstallWidgetFile {
                            request_id,
                            package,
                        },
                    ),
                    Err(error) => {
                        tracing::warn!(%error, "refused widget package file from {instance_id}");
                        protocol_state.note_install_status(
                            &instance_id,
                            request_id,
                            bmc_widget_protocol::WidgetInstallStatus::Unavailable,
                        );
                        protocol_state.emit_widget_install_status(
                            &instance_id,
                            request_id,
                            bmc_widget_protocol::WidgetInstallStatus::Unavailable,
                        );
                    }
                }
            }
            deck_widget_surface_v2::Request::UninstallWidget {
                request_id,
                package,
            } => {
                tracing::info!(
                    "Widget {} uninstall_widget: req={request_id} package={package}",
                    instance_id
                );
                queue_package_request(
                    state.deck_widget_state(),
                    instance_id,
                    request_id,
                    bmc_widget_protocol::ActionPayload::UninstallWidget {
                        request_id,
                        package,
                    },
                );
            }
            other => {
                // `deck_widget_surface_v2::Request` is `#[non_exhaustive]`,
                // so the compiler cannot guarantee exhaustiveness. Any
                // variant added to the protocol but not yet handled here
                // is a programming error — log it loudly instead of
                // silently dropping widget traffic.
                tracing::warn!(
                    "Rejecting unknown widget surface request from instance {instance_id}: {other:?}"
                );
            }
        }
    }

    fn destroyed(
        state: &mut D,
        client_id: ClientId,
        resource: &DeckWidgetSurfaceV2,
        data: &WidgetSurfaceUserData,
    ) {
        state.detach_widget_surface(&data.instance_id, &client_id, &resource.id());
    }
}

/// Queue `action`, unless `request_id` names the widget's package file install:
/// the action's last status would end that install early.
fn queue_package_request(
    protocol_state: &mut DeckWidgetProtocolState,
    instance_id: InstanceId,
    request_id: u32,
    action: bmc_widget_protocol::ActionPayload,
) {
    if protocol_state.is_file_install(&instance_id, request_id) {
        tracing::warn!("refused {instance_id} reusing its package file's request id");
        protocol_state.emit_widget_install_status(
            &instance_id,
            request_id,
            bmc_widget_protocol::WidgetInstallStatus::Busy,
        );
        return;
    }
    protocol_state.add_action(instance_id, action);
}

pub fn create_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<DeckWidgetManagerV3, (), D>
        + Dispatch<DeckWidgetManagerV3, WidgetManagerUserData, D>
        + Dispatch<DeckWidgetSurfaceV2, WidgetSurfaceUserData, D>
        + DeckWidgetHandler
        + 'static,
{
    display
        .create_global::<D, DeckWidgetManagerV3, ()>(DeckWidgetManagerV3::interface().version, ());
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn file_holding(bytes: &[u8]) -> std::os::fd::OwnedFd {
        let mut file = tempfile::tempfile().expect("BUG: a temp file opens");
        file.write_all(bytes)
            .expect("BUG: the temp file takes the bytes");
        file.into()
    }

    #[test]
    fn a_package_file_reads_back_whole() {
        let package = read_package_file(file_holding(b"nar"), 3).expect("BUG: the size matches");

        assert_eq!(package, bmc_widget_protocol::PackageFile(b"nar".to_vec()));
    }

    #[test]
    fn an_uninstall_request_becomes_an_action() {
        let mut state = DeckWidgetProtocolState::new();
        let uninstall = bmc_widget_protocol::ActionPayload::UninstallWidget {
            request_id: 7,
            package: "widget-weather".to_owned(),
        };

        queue_package_request(&mut state, "widget-1".to_owned(), 7, uninstall.clone());

        assert_eq!(
            state.drain_actions(),
            vec![("widget-1".to_owned(), uninstall)]
        );
    }

    #[test]
    fn a_request_reusing_the_package_files_id_is_refused() {
        let mut state = DeckWidgetProtocolState::new();
        state.begin_file_install(&"widget-1".to_owned(), 7);

        queue_package_request(
            &mut state,
            "widget-1".to_owned(),
            7,
            bmc_widget_protocol::ActionPayload::UninstallWidget {
                request_id: 7,
                package: "widget-weather".to_owned(),
            },
        );

        assert_eq!(
            state.drain_actions(),
            Vec::new(),
            "its status would end the file install early"
        );
    }

    #[test]
    fn a_package_file_over_the_cap_is_refused_unread() {
        let over = bmc_widget_protocol::MAX_PACKAGE_FILE_BYTES + 1;

        assert!(
            read_package_file(file_holding(b"nar"), over).is_err(),
            "the compositor must not allocate what a widget announces"
        );
    }
}

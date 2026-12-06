//! FigCraft's provider requests on the shared host transport. The editor owns documents and
//! Recents, and craft-web-host owns message validation, origin checks and browser events.
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use craft_web_host::provider::{Destination, MAX_FILE_BYTES};
use craft_web_host::web::{Host, ProviderMessage, ProviderRequest};
use figcraft_ui_egui::{FigApp, file_providers, windows::TabClose};
use serde_json::Value;

use crate::host_saves::DEFAULT_TIMEOUT_MS;

pub(super) const MAX_INBOX: usize = 32;

#[derive(Default)]
pub(super) struct Requests {
    nonce: Option<String>,
    deadlines: HashMap<String, u64>,
}

impl Requests {
    pub(super) fn receive(&mut self, fig: &mut FigApp, message: ProviderMessage) {
        let files = fig.file_providers.clone();
        let result = match message {
            ProviderMessage::Resources { connection_id, resources } => self.nonce().and_then(|nonce| {
                let resources = resources
                    .into_iter()
                    .filter(|resource| match resource.name.rsplit_once('.') {
                        Some((_, ext)) => ext.eq_ignore_ascii_case("figcraft"),
                        None => false,
                    })
                    .map(|resource| file_providers::Resource {
                        id: resource.id,
                        name: resource.name,
                        updated_at: resource.updated_at.unwrap_or_default(),
                    })
                    .collect();
                files.accept_host_resources(connection_id, nonce, resources)
            }),
            ProviderMessage::Enabled { connection_id, enabled } if files.is_host_connection(&connection_id) => files.set_enabled(enabled),
            ProviderMessage::Disconnect { connection_id } if files.is_host_connection(&connection_id) => {
                fig.settle_file_provider();
                if fig.ui.close_after_save_as.is_some_and(|uid| files.pending_for(uid)) {
                    fig.ui.close_after_save_as = None;
                }
                if matches!(fig.ui.close_tab, Some(TabClose::SavingToProvider(_))) {
                    fig.ui.close_tab = None;
                }
                files.disconnect_host(&connection_id);
                self.deadlines.clear();
                Ok(())
            }
            ProviderMessage::Opened { connection_id, request_id, name, data }
                if files.is_host_connection(&connection_id) && files.expects_open(&request_id) =>
            {
                self.deadlines.remove(&request_id);
                let read = data
                    .bytes(MAX_FILE_BYTES)
                    .map_err(|_| "The provider didn't supply readable project bytes".to_string())
                    .and_then(|bytes| files.open(request_id.clone(), name, bytes));
                if let Err(error) = &read {
                    files.fail_host_request(&request_id, error);
                }
                read
            }
            ProviderMessage::OpenFailed { connection_id, request_id, error }
                if files.is_host_connection(&connection_id) && files.expects_open(&request_id) =>
            {
                self.deadlines.remove(&request_id);
                files.fail_host_request(&request_id, &error);
                Ok(())
            }
            ProviderMessage::Destination { connection_id, request_id, destination, name, resource_id }
                if files.is_host_connection(&connection_id) =>
            {
                let destination = match destination {
                    Destination::Provider => "provider",
                    Destination::Device => "device",
                    Destination::Cancel => "cancel",
                };
                let name = name.or_else(|| files.dialog_filename(&request_id)).unwrap_or_default();
                let result = files.resolve_host_dialog(&request_id, destination, &name, resource_id);
                if result.is_ok() {
                    self.deadlines.remove(&request_id);
                }
                result
            }
            ProviderMessage::Saved { connection_id, request_id, resource_id } if files.is_host_connection(&connection_id) => {
                let result = files.result(request_id.clone(), "saved".into(), resource_id);
                if result.is_ok() {
                    self.deadlines.remove(&request_id);
                }
                result
            }
            ProviderMessage::SaveFailed { connection_id, request_id, .. } if files.is_host_connection(&connection_id) => {
                let result = files.result(request_id.clone(), "failed".into(), String::new());
                if result.is_ok() {
                    self.deadlines.remove(&request_id);
                }
                result
            }
            _ => return,
        };
        if let Err(error) = result {
            log::warn!("FigCraft provider message ignored: {error}");
        }
    }

    pub(super) fn send(&mut self, host: &Host, files: &file_providers::Host, ctx: &egui::Context, now_ms: u64) {
        let repaint = files.publish_events_with(
            |fields, bytes| self.post(host, files, fields, bytes.as_deref(), now_ms),
            |error| log::warn!("FigCraft provider request could not be delivered: {error}"),
        );
        if repaint {
            ctx.request_repaint();
        }
        self.wake(ctx, now_ms);
    }

    fn post(&mut self, host: &Host, files: &file_providers::Host, fields: &Value, bytes: Option<&[u8]>, now_ms: u64) -> Result<(), String> {
        let kind = fields["type"].as_str().unwrap_or_default();
        if !matches!(kind, "openRequested" | "saveDialog" | "save") {
            return Ok(());
        }
        let connection_id = field(fields, "connectionId")?;
        let request_id = field(fields, "requestId")?;
        if !files.is_host_connection(connection_id) {
            return Err("provider connection changed".into());
        }
        let resource_id = fields["resourceId"].as_str();
        if kind == "openRequested" {
            host.post_provider(ProviderRequest::Open { connection_id, request_id, resource_id: field(fields, "resourceId")? })?;
        } else {
            let document_id = field(fields, "documentId")?;
            let name = field(fields, "filename")?;
            let save_as = fields["intent"].as_str() == Some("saveAs");
            if kind == "saveDialog" {
                host.post_provider(ProviderRequest::ChooseDestination { connection_id, request_id, document_id, name, save_as, resource_id })?;
            } else {
                let bytes = bytes.ok_or("provider save is missing its capture")?;
                if fields["destination"].as_str() == Some("device") {
                    crate::web::download(name, bytes).map_err(|_| "browser download refused")?;
                    return files.result(request_id.into(), "download".into(), String::new());
                }
                host.post_provider(ProviderRequest::Save { connection_id, request_id, document_id, name, save_as, resource_id, bytes })?;
            }
        }
        self.deadlines.insert(request_id.into(), now_ms.saturating_add(DEFAULT_TIMEOUT_MS));
        Ok(())
    }

    pub(super) fn expire(&mut self, files: &file_providers::Host, ctx: &egui::Context, now_ms: u64) {
        self.deadlines.retain(|request, deadline| {
            if *deadline > now_ms {
                return true;
            }
            files.fail_host_request(request, "The file provider did not respond in time");
            false
        });
        self.wake(ctx, now_ms);
    }

    fn wake(&self, ctx: &egui::Context, now_ms: u64) {
        if let Some(deadline) = self.deadlines.values().min() {
            ctx.request_repaint_after(Duration::from_millis(deadline.saturating_sub(now_ms)));
        }
    }

    fn nonce(&mut self) -> Result<&str, String> {
        if self.nonce.is_none() {
            let crypto = web_sys::window().and_then(|window| window.crypto().ok()).ok_or("browser randomness is unavailable")?;
            let mut bytes = [0_u8; 16];
            crypto.get_random_values_with_u8_array(&mut bytes).map_err(|_| "couldn't initialize the provider request counter")?;
            let mut nonce = String::with_capacity(32);
            for byte in bytes {
                write!(&mut nonce, "{byte:02x}").map_err(|_| "couldn't format the provider request counter")?;
            }
            self.nonce = Some(nonce);
        }
        self.nonce.as_deref().ok_or_else(|| "provider request counter is unavailable".into())
    }
}

fn field<'a>(object: &'a Value, name: &str) -> Result<&'a str, String> {
    object[name].as_str().ok_or_else(|| format!("provider request is missing {name}"))
}

//! FigCraft plugins: the manifest (`figcraft-plugin.json`) and the WebAssembly sandbox a plugin
//! runs in, and the widget descriptions a plugin hands back. The engine decides what a plugin may
//! do (its permissions, which commands it may call, one undo step per run, panel or widget
//! callback, where settings are kept); this crate only runs modules safely: a metered interpreter
//! with a memory cap, no WASI and a handful of host functions. See `docs/plugins.md`.

pub mod bundle;
pub mod manifest;
mod sandbox;
pub mod widget;

pub use manifest::{API_VERSION, Access, MANIFEST_FILE, Manifest, Network, Panel, Param, ParamKind, Permissions, Placement, PluginCommand};
pub use sandbox::{
    CONSOLE_LINES, CONSOLE_MESSAGE_BYTES, ENTRY, Host, IMPORT_MODULE, Instance, Limits, PluginError, RunOutput, UiChange, bounded_text, check_module,
    run,
};
pub use widget::{FieldOptions, MenuItem, MenuKind, WidgetHover, WidgetKind, WidgetNode, WidgetRender, WidgetTimer};

/// Generate a snippet from one inspected layer. Automatic callbacks have no access
/// to engine commands, settings, files or the network.
pub fn generate_code(bytes: &[u8], layer: serde_json::Value, limits: &Limits) -> Result<String, PluginError> {
    struct CodeHost(u64);
    impl Host for CodeHost {
        fn call(&mut self, _: &str, _: &str) -> Result<String, String> {
            Err("commands are unavailable during code generation".into())
        }
        fn selection(&mut self) -> String {
            format!("[{}]", self.0)
        }
        fn notify(&mut self, _: &str) {}
    }
    let id = layer["id"].as_u64().ok_or_else(|| PluginError::Failed("expected a layer id".into()))?;
    let input = serde_json::json!({"api": 15, "command": "codegen", "selection": [id], "params": {"layer": layer}});
    let result = run(bytes, &input.to_string(), limits, &mut CodeHost(id))?;
    serde_json::from_str::<String>(&result.output).map_err(|_| PluginError::Failed("expected code as a JSON string".into()))
}

#[cfg(test)]
mod bundle_tests;
#[cfg(test)]
mod libraries_tests;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod save_file_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod v2_tests;
#[cfg(test)]
mod widget_tests;

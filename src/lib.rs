//! Google Drive for Otake: a folder of a Drive and a folder of a workspace kept in step, both
//! ways. Documents Google keeps in its own form (Docs, Sheets, Slides) come as Word, Excel
//! and PowerPoint files and are not sent back.
//!
//! The plugin lists the Drive folder and moves single files. Otake does the comparing, keeps
//! both versions of a file changed on both sides, runs the sign-in and holds the tokens: this
//! module never sees one.

mod connector;
mod drive;
mod tools;
mod views;

use otake_plugin_sdk::host::state;
use otake_plugin_sdk::{export, json, Describe, Error, Plugin, Result, Value};

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Default)]
pub struct Drive;

impl Plugin for Drive {
    fn describe(&mut self) -> Result<Describe> {
        Ok(Describe {
            tools: tools::declared(),
            views: views::declared(),
            processors: Vec::new(),
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if let Some(answer) = otake_plugin_sdk::connector::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = otake_plugin_sdk::tools::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = otake_plugin_sdk::views::dispatch(self, method, &params) {
            return answer;
        }
        match method {
            // Asked once after a sign-in: who it is, to show beside "Sign out".
            "auth.account" => {
                let name = drive::account()?;
                state::set("account", &name)?;
                Ok(json!({"name": name}))
            }
            other => Err(Error::not_found(format!(
                "Google Drive has no method `{other}`"
            ))),
        }
    }
}

export!(Drive);

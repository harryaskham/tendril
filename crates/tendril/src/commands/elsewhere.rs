//! What the MCP tools add to the commands: acting on another machine, and pictures as pictures.

use std::process::{Command, Stdio};

use mcp_cli::{ContentBlock, ErrorCategory, JsonEnvelope, JsonError, ToolOutput};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::TargetScope;
use crate::config::{CaptureDefaults, TendrilConfig};
use crate::error::TendrilError;

/// MCP pictures fit this square unless the call or the configuration says otherwise. Text in a
/// window is legible at this size; the commands' own default is smaller because they print base64.
const PICTURE_SIDE: u32 = 1024;

/// Where a call acts, when that is not the machine the MCP server runs on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    /// Act on another machine over SSH, for example `user@host`. It needs Tendril too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Act on the Windows desktop from WSL. With `remote`, the WSL is on that machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wsl_tunnel: Option<bool>,
    /// Act on an Android device through adb: its serial, or `auto` for the only one connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android: Option<String>,
}

impl Place {
    fn flags(&self) -> Result<Vec<String>, TendrilError> {
        let mut flags = Vec::new();
        if let Some(remote) = filled(self.remote.as_ref()) {
            // ssh would read it as an option.
            if remote.starts_with('-') {
                return Err(TendrilError::validation(
                    "`remote` is a host name, such as `user@host`",
                )
                .with_field("remote"));
            }
            flags.extend(["--remote".to_owned(), remote.clone()]);
        }
        if self.wsl_tunnel == Some(true) {
            flags.push("--wsl-tunnel".to_owned());
        }
        if let Some(android) = filled(self.android.as_ref()) {
            flags.extend(["--android".to_owned(), android.clone()]);
        }
        Ok(flags)
    }

    /// Run a command there and return its data, or `None` when "there" is here.
    pub(super) fn call(
        &self,
        scope: &TargetScope,
        command: &[String],
    ) -> Option<Result<Value, JsonError>> {
        let flags = match self.flags() {
            Ok(flags) if flags.is_empty() => return None,
            Ok(flags) => flags,
            Err(error) => return Some(Err(error.to_json_error())),
        };
        if scope.x11_display.is_some() {
            return Some(Err(TendrilError::validation(
                "`x11_display` is for this machine; leave it out with `remote`, `wsl_tunnel` or `android`",
            )
            .with_field("x11_display")
            .to_json_error()));
        }
        let mut arguments = vec!["--json".to_owned()];
        arguments.extend(flags);
        for (flag, value) in [
            ("--window", &scope.window),
            ("--display", &scope.display),
            ("--camera", &scope.camera),
        ] {
            if let Some(value) = value {
                arguments.push(format!("{flag}={value}"));
            }
        }
        arguments.extend_from_slice(command);
        Some(run_tendril(&arguments))
    }
}

fn filled(value: Option<&String>) -> Option<&String> {
    value.filter(|value| !value.trim().is_empty())
}

fn run_tendril(arguments: &[String]) -> Result<Value, JsonError> {
    let failure = |message: String| {
        JsonError::new(ErrorCategory::ExecutionFailure, "elsewhere_failed", message)
    };
    let program = std::env::current_exe()
        .map_err(|error| failure(format!("could not find the Tendril program: {error}")))?;
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| failure(format!("could not start Tendril: {error}")))?;
    match serde_json::from_slice::<JsonEnvelope<Value>>(&output.stdout) {
        Ok(JsonEnvelope::Success { data, .. }) => Ok(data),
        Ok(JsonEnvelope::Error { error, .. }) => Err(error),
        Err(_) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(failure(format!(
                "Tendril there did not answer in a form this one understands; it may need an update. {}",
                stderr.trim()
            )))
        }
    }
}

/// The size a picture has to fit: what the call asks for, or what the configuration sets, or
/// [`PICTURE_SIDE`]. A call that gives one side leaves the other free.
pub(super) fn picture_size(
    width: Option<u32>,
    height: Option<u32>,
    config: &TendrilConfig,
) -> (u32, u32) {
    let free = |side: Option<u32>| side.unwrap_or(u32::MAX);
    if width.is_some() || height.is_some() {
        return (free(width), free(height));
    }
    let usual = CaptureDefaults::default();
    if (config.capture.max_width, config.capture.max_height) == (usual.max_width, usual.max_height)
    {
        (PICTURE_SIDE, PICTURE_SIDE)
    } else {
        (
            free(config.capture.max_width),
            free(config.capture.max_height),
        )
    }
}

/// Take the picture out of a result's data and send it as an image instead of base64 text.
pub(super) fn with_picture(mut data: Value) -> ToolOutput<Value> {
    let holder = if data.get("image_base64").is_some() {
        Some(&mut data)
    } else {
        data.pointer_mut("/screen/picture")
    };
    let image = holder.and_then(Value::as_object_mut).and_then(|holder| {
        let Some(Value::String(image)) = holder.remove("image_base64") else {
            return None;
        };
        let mime_type = holder
            .get("media_type")
            .and_then(Value::as_str)
            .unwrap_or("image/png")
            .to_owned();
        Some(ContentBlock::Image {
            data: image,
            mime_type,
        })
    });
    let output = ToolOutput::new(data);
    match image {
        Some(image) => output.with_content(image),
        None => output,
    }
}

#[cfg(test)]
mod tests {
    use mcp_cli::ContentBlock;
    use serde_json::json;

    use super::{Place, picture_size, with_picture};
    use crate::commands::TargetScope;
    use crate::config::TendrilConfig;

    #[test]
    fn a_picture_leaves_the_data_and_becomes_an_image() {
        let output = with_picture(json!({
            "media_type": "image/jpeg", "image_base64": "AAAA", "resized": true
        }));
        assert_eq!(
            output.data,
            json!({ "media_type": "image/jpeg", "resized": true })
        );
        assert_eq!(
            output.content,
            vec![ContentBlock::Image {
                data: "AAAA".to_owned(),
                mime_type: "image/jpeg".to_owned()
            }]
        );

        let output = with_picture(json!({
            "screen": { "summary": "1 area changed.", "picture": {
                "media_type": "image/png", "image_base64": "BBBB", "width": 4
            }}
        }));
        assert_eq!(output.content.len(), 1);
        assert!(!output.data.to_string().contains("BBBB"));

        let output = with_picture(json!({ "screen": { "summary": "Nothing changed." } }));
        assert!(output.content.is_empty());
    }

    #[test]
    fn a_picture_fits_what_the_call_asks_for_first() {
        let mut config = TendrilConfig::default();
        assert_eq!(picture_size(None, None, &config), (1024, 1024));
        assert_eq!(picture_size(Some(1600), None, &config), (1600, u32::MAX));
        config.capture.max_width = Some(300);
        assert_eq!(picture_size(None, None, &config), (300, 512));
    }

    #[test]
    fn a_call_without_a_place_stays_here() {
        let scope = TargetScope::default();
        assert!(Place::default().call(&scope, &[]).is_none());
        let empty = Place {
            remote: Some(String::new()),
            wsl_tunnel: Some(false),
            android: None,
        };
        assert!(empty.call(&scope, &[]).is_none());
    }

    #[test]
    fn a_host_that_looks_like_an_option_is_refused() {
        let place = Place {
            remote: Some("-oProxyCommand=true".to_owned()),
            ..Place::default()
        };
        let error = place
            .call(&TargetScope::default(), &["list".to_owned()])
            .expect("it is not here")
            .expect_err("it is not a host");
        assert!(error.message.contains("host name"));
    }
}

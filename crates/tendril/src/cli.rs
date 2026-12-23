use std::path::PathBuf;

use clap::{ArgAction, Args, Parser, Subcommand, ValueEnum};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Recommended high-level workflow for agents and operators.
pub const WORKFLOW_HINT: &str =
    "Recommended workflow: tendril list -> tendril capture -> tendril run";

/// Top-level Tendril CLI.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "tendril",
    version,
    about = "Stateless desktop inspection and control for agents.",
    long_about = None,
    disable_help_subcommand = true,
    propagate_version = true
)]
pub struct TendrilCli {
    /// Emit machine-readable JSON envelopes.
    #[arg(long, global = true)]
    pub json: bool,

    /// Scope target-aware commands to a window: its id from `list`, or its title or program when
    /// only one window has it.
    #[arg(long, global = true)]
    pub window: Option<String>,

    /// Scope target-aware commands to a display.
    #[arg(long, global = true)]
    pub display: Option<String>,

    /// Scope `capture` to a camera / video capture device.
    ///
    /// Pass an id from `tendril list`. Mutually exclusive with
    /// `--window`/`--display`. Captures one frame through ffmpeg using
    /// `AVFoundation` (macOS), V4L2 (Linux), or `DirectShow` (Windows).
    #[arg(long, global = true)]
    pub camera: Option<String>,

    /// Execute this Tendril invocation on a remote host over SSH.
    ///
    /// The remote host must have `tendril` on PATH (or set
    /// `TENDRIL_REMOTE_BIN` on the remote side). For Linux desktops, Tendril
    /// bootstraps X11/Wayland session variables before launching the remote
    /// command so SSH logins do not need `DISPLAY/WAYLAND_DISPLAY` pre-wired.
    #[arg(long, global = true, value_name = "USER@HOST")]
    pub remote: Option<String>,

    /// Proxy this invocation from WSL/Linux to a Windows-host Tendril binary.
    ///
    /// The Windows side must have `tendril.exe` on PATH, or set
    /// `TENDRIL_WSL_WINDOWS_BIN` to the Windows executable path visible from
    /// the Linux/WSL environment. This flag composes with --remote by being
    /// forwarded to the remote Tendril process.
    #[arg(long, global = true)]
    pub wsl_tunnel: bool,

    /// Drive an Android device or emulator through adb instead of the desktop backend.
    ///
    /// Pass an adb serial such as `sgu24:5555`, `emulator-5554`, or `auto` to
    /// select the single connected device. When omitted, Tendril also honors
    /// `TENDRIL_ANDROID_SERIAL`.
    #[arg(long, global = true, value_name = "SERIAL")]
    pub android: Option<String>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

impl TendrilCli {
    #[must_use]
    pub fn agent_help() -> String {
        format!(
            "Tendril is a stateless desktop inspection and control CLI for agents.\n\nWorkflow:\n  1. list targets:    tendril list --json\n  2. remote targets:  tendril --remote me@box list --json\n  3. WSL host:        tendril --wsl-tunnel list --json\n  4. Android device:  tendril --android sgu24:5555 list --json\n  5. list elements:   tendril --window <id> list-elements --json\n  6. capture state:   tendril --window <id> capture --json\n  7. capture camera:  tendril --camera <id> capture -o /tmp/camera.png\n  8. save to file:    tendril --window <id> capture -o /tmp/screen.png\n  9. run input:       tendril --window <id> run 'send(\"hello\")'\n  10. press a button: tendril --window <id> run 'click(\"Save\")'\n  11. fill a field:   tendril --window <id> run 'fill(\"Title\", \"Ridge loop\")'\n  12. read clipboard: tendril clipboard get --json\n  13. reuse a target: eval \"$(tendril --window <id> alias --name desk)\"\n\nCommands:\n  list           Discover windows, displays, cameras, and Android devices\n  list-elements  Discover UI elements for a window/display or Android device\n  capture        Capture a screenshot or one camera frame\n  run            Type text or execute an input sequence against a target\n  clipboard      Read or serve Linux/X11 text selections for deterministic browser↔OS transfer\n  alias          Emit a shell helper that pre-fills --window/--display\n  update         Update Tendril through the shared updatable-cli release flow\n  version        Print the running Tendril version\n  mcp            Serve Tendril over MCP stdio\n\nUse --json for machine-readable success/error envelopes.\nUse --remote user@host to proxy any invocation over ssh; Linux remotes auto-discover X11/Wayland session variables when SSH did not inherit them.\nUse -o/--output on capture to save the image directly to a file.\nUse --help on any subcommand for detailed flags.\n\n{WORKFLOW_HINT}\n"
        )
    }
}

/// Top-level commands scaffolded for future feature work.
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Discover windows, displays, cameras, and other targets.
    List(ListCommand),
    /// List lower-level UI elements for a window/display or globally.
    #[command(name = "list-elements")]
    ListElements(ElementListCommand),
    /// Capture a screenshot from a window/display or one camera frame.
    Capture(CaptureCommand),
    /// Execute input against a target.
    Run(RunCommand),
    /// Read or serve an OS clipboard/text selection.
    Clipboard(ClipboardCommand),
    /// Emit shell helpers for repeated targeting.
    Alias(AliasCommand),
    /// Update Tendril through the shared updatable-cli release flow.
    Update(UpdateCommand),
    /// Print the running Tendril version.
    Version,
    /// Report input and screen-capture permission status for this platform.
    Permissions(PermissionsCommand),
    /// Expose the CLI surface over MCP stdio.
    ///
    /// Note: the global --window, --display, --camera, and --json flags are inherited
    /// from the top-level CLI but DO NOT apply to the MCP server. MCP tool
    /// calls carry their own `target` and option arguments in each request
    /// payload. Passing those flags to `tendril mcp ...` is rejected with a
    /// validation error to avoid silently ignored configuration.
    Mcp(McpCommand),
}

impl Command {
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::List(_) => "list",
            Self::ListElements(_) => "list-elements",
            Self::Capture(_) => "capture",
            Self::Run(_) => "run",
            Self::Clipboard(_) => "clipboard",
            Self::Alias(_) => "alias",
            Self::Update(_) => "update",
            Self::Version => "version",
            Self::Permissions(_) => "permissions",
            Self::Mcp(_) => "mcp",
        }
    }
}

/// Report input and screen-capture permission status for the active platform adapter.
///
/// This is a read-only probe by default: it reports whether Screen Recording,
/// Accessibility (input control) and Camera access are granted, unknown,
/// denied, or not required, along with remediation guidance. It performs no
/// capture or input.
///
/// Pass `--request` (macOS, foreground/operator sessions only) to opt into
/// programmatically surfacing the real OS permission prompts and opening the
/// matching System Settings panes. `--request` is never auto-fired and is a
/// no-op prompt-wise for headless/daemon callers by design (bd-28c0f6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct PermissionsCommand {
    /// Opt-in: programmatically surface the OS permission prompts and open the
    /// matching System Settings panes instead of only reporting status.
    ///
    /// macOS only. Intended for interactive/operator sessions; the default
    /// (omit the flag) stays a read-only probe so headless/daemon callers are
    /// never blocked on a GUI dialog.
    #[arg(long)]
    #[serde(default)]
    pub request: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct ListCommand {
    /// Android only: include all launchable apps as switchable window targets.
    #[arg(long = "all-apps")]
    #[serde(default)]
    pub all_apps: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct ElementListCommand {
    /// Include elements outside the target bounds when the platform backend reports them.
    #[arg(long)]
    #[serde(default)]
    pub include_offscreen: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct CaptureCommand {
    #[arg(long)]
    pub max_width: Option<u32>,

    #[arg(long)]
    pub max_height: Option<u32>,

    #[arg(long)]
    pub format: Option<String>,

    #[arg(long)]
    pub compression: Option<u8>,

    /// Write the decoded image to a file. Side-effecting: when combined with
    /// --json the JSON envelope is still printed to stdout.
    #[arg(short = 'o', long)]
    #[serde(skip)]
    pub output: Option<PathBuf>,

    /// Maximum time (milliseconds) to wait for the underlying capture backend
    /// before giving up. On Wayland this bounds both the xdg-desktop-portal
    /// screenshot D-Bus call and the `grim` fallback subprocess so a hung
    /// portal or compositor cannot freeze an agent session.
    #[arg(long = "timeout-ms")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
#[allow(clippy::struct_excessive_bools)]
pub struct RunCommand {
    /// Disable the default host-local execution lock/queue for this run.
    #[arg(long = "no-lock")]
    #[serde(default)]
    pub no_lock: bool,

    /// Maximum time in milliseconds to wait for the host-local execution lock.
    #[arg(long = "lock-timeout-ms")]
    pub lock_timeout_ms: Option<u64>,

    /// Age in milliseconds after which an unrefreshed lock/ticket is considered stale.
    #[arg(long = "lock-stale-ms")]
    pub lock_stale_ms: Option<u64>,

    /// Override the host-local execution lock root path for advanced workflows.
    #[arg(long = "lock-path")]
    pub lock_path: Option<PathBuf>,

    /// Longest time in milliseconds to wait for the screen to settle afterwards (default 2500).
    #[arg(long = "settle-ms")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle_ms: Option<u64>,

    /// Who is acting, such as your session's name. The person at the desktop sees it on a red
    /// edge round the window. Default: `$TENDRIL_AGENT`.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,

    /// What you are doing, in a few words that follow "is": `filling in the trail log`. It stands
    /// beside your name.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,

    /// Act without looking: no waiting, no picture and no list of changes.
    #[arg(long = "no-picture")]
    #[serde(default)]
    pub no_picture: bool,

    /// Fit the picture of the result into this width.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,

    /// Fit the picture of the result into this height.
    #[arg(long)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,

    /// Write the picture of the result to a file, with a red box round each change.
    #[arg(short = 'o', long, conflicts_with = "no_picture")]
    #[serde(skip)]
    pub output: Option<PathBuf>,

    /// Put the picture into the JSON as base64. The MCP server asks for this from other machines.
    #[arg(long = "inline-picture", hide = true)]
    #[serde(skip)]
    pub inline_picture: bool,

    /// Text or DSL input definition, e.g. `send("hi")`, `lclick(10,20)`, `hover(10,20)`, `dblclick(10,20)`, `scroll(10,20,3)`, `click("Save")` or `click(@k7q2xd)` for a control by name or id, or `fill("Title", "Ridge loop")`. Commas or new lines separate actions: `fill("Title", "Ridge loop"), click("Save")`.
    pub input_definition: Option<String>,

    /// Restore the window/app focus that was active before the run, when the
    /// active platform adapter can observe and restore focus. This is the
    /// default to minimize disruption on shared desktops.
    #[arg(long = "restore-focus", default_value_t = true, action = ArgAction::SetTrue)]
    #[serde(default = "default_restore_focus")]
    pub restore_focus: bool,

    /// Preserve legacy behavior for workflows that intentionally leave focus
    /// on the automation target after `tendril run`.
    #[arg(long = "no-restore-focus", action = ArgAction::SetTrue)]
    #[serde(default)]
    pub no_restore_focus: bool,
}

impl Default for RunCommand {
    fn default() -> Self {
        Self {
            no_lock: false,
            lock_timeout_ms: None,
            lock_stale_ms: None,
            lock_path: None,
            settle_ms: None,
            agent: None,
            doing: None,
            no_picture: false,
            max_width: None,
            max_height: None,
            output: None,
            inline_picture: false,
            input_definition: None,
            restore_focus: true,
            no_restore_focus: false,
        }
    }
}

fn default_restore_focus() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct ClipboardCommand {
    #[command(subcommand)]
    pub command: ClipboardSubcommand,
}

#[derive(Debug, Clone, PartialEq, Eq, Subcommand, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ClipboardSubcommand {
    /// Read a text selection from the OS clipboard.
    Get(ClipboardGetCommand),
    /// Own and serve a text selection for other applications to paste.
    Set(ClipboardSetCommand),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct ClipboardGetCommand {
    /// X11 selection to read: `clipboard` (Ctrl+C/Ctrl+V) or `primary` (selection/middle-click).
    #[arg(long)]
    pub selection: Option<String>,

    /// Maximum time in milliseconds to wait for the owner to answer.
    #[arg(long = "timeout-ms")]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct ClipboardSetCommand {
    /// X11 selection to serve: `clipboard` (Ctrl+C/Ctrl+V) or `primary` (selection/middle-click).
    #[arg(long)]
    pub selection: Option<String>,

    /// Text to expose through the selection while this process serves requests.
    #[arg(long)]
    pub text: String,

    /// Time in milliseconds to stay alive serving paste/read requests.
    #[arg(long = "serve-ms")]
    pub serve_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct AliasCommand {
    #[arg(long)]
    pub shell: Option<String>,

    #[arg(long)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Args, Serialize, Deserialize, JsonSchema)]
pub struct UpdateCommand {
    /// Update operation: `run` (default), `check`, or `status`.
    #[arg(value_enum, default_value_t = UpdateAction::Run)]
    #[serde(default)]
    pub action: UpdateAction,

    /// Override the GitHub repository in owner/name form.
    #[arg(long)]
    pub repository: Option<String>,

    /// Directory where Tendril is installed. Defaults to ~/.local/bin.
    #[arg(long = "install-dir")]
    pub install_dir: Option<PathBuf>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum UpdateAction {
    /// Download, verify, stage, and promote the latest release.
    #[default]
    Run,
    /// Check the latest GitHub release without installing it.
    Check,
    /// Report local installed/staged updater paths and state.
    Status,
}

#[derive(Debug, Clone, Args)]
#[command(long_about = "Expose the Tendril CLI surface over MCP.\n\n\
Note: the global --window, --display, --camera, and --json flags are inherited from the\n\
top-level CLI but DO NOT apply to the MCP server. MCP tool calls carry their\n\
own `target` and option arguments in each request payload. Passing those\n\
flags to `tendril mcp ...` will be rejected with an error to avoid silently\n\
ignored configuration.")]
pub struct McpCommand {
    #[command(subcommand)]
    pub command: McpSubcommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum McpSubcommand {
    /// Serve MCP tools over stdio.
    ///
    /// The server reads JSON-RPC requests from stdin and writes responses to
    /// stdout. Target scoping (window/display/camera) and JSON envelope formatting
    /// are controlled per-call via the MCP tool arguments, not via top-level
    /// CLI flags. Passing --window, --display, --camera, or --json alongside this
    /// subcommand is rejected.
    Stdio,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Command, TendrilCli, UpdateAction};

    #[test]
    fn agent_help_includes_workflow_hint() {
        let help = TendrilCli::agent_help();

        assert!(help.contains("Workflow:"));
        assert!(help.contains("tendril list --json"));
        assert!(help.contains("tendril --remote me@box list --json"));
        assert!(help.contains("capture --json"));
        assert!(help.contains("capture -o /tmp/screen.png"));
        assert!(help.contains(" run 'send(\"hello\")'"));
        assert!(help.contains("clipboard get --json"));
        assert!(help.contains("alias --name desk"));
        assert!(help.contains("update"));
        assert!(help.contains("version"));
    }

    #[test]
    fn parses_permissions_request_flag() {
        let with = TendrilCli::parse_from(["tendril", "permissions", "--request"]);
        let Some(Command::Permissions(command)) = with.command else {
            panic!("permissions command should parse");
        };
        assert!(command.request);

        let without = TendrilCli::parse_from(["tendril", "permissions"]);
        let Some(Command::Permissions(command)) = without.command else {
            panic!("permissions command should parse");
        };
        assert!(
            !command.request,
            "request should default to false (read-only probe)"
        );
    }

    #[test]
    fn parses_version_command_without_mutating_subcommands() {
        let cli = TendrilCli::parse_from(["tendril", "version"]);
        assert!(matches!(cli.command, Some(Command::Version)));
        assert!(
            TendrilCli::try_parse_from(["tendril", "version", "bump", "patch"]).is_err(),
            "the installed CLI must not expose the old repository-mutating bump tool"
        );
    }

    #[test]
    fn update_defaults_to_run_and_accepts_read_only_actions() {
        let default = TendrilCli::parse_from(["tendril", "update"]);
        let Some(Command::Update(command)) = default.command else {
            panic!("update command should parse");
        };
        assert_eq!(command.action, UpdateAction::Run);

        let check = TendrilCli::parse_from(["tendril", "update", "check"]);
        let Some(Command::Update(command)) = check.command else {
            panic!("update check should parse");
        };
        assert_eq!(command.action, UpdateAction::Check);
    }

    #[test]
    fn parses_wsl_tunnel_flag_as_global_proxy_mode() {
        let cli = TendrilCli::parse_from(["tendril", "--wsl-tunnel", "--json", "list"]);

        assert!(cli.wsl_tunnel);
        assert!(cli.json);
        assert!(matches!(cli.command, Some(Command::List(_))));
    }

    #[test]
    fn command_name_maps_each_subcommand_to_its_stable_label() {
        fn name_of(args: &[&str]) -> &'static str {
            TendrilCli::parse_from(args)
                .command
                .expect("a subcommand should parse")
                .name()
        }

        assert_eq!(name_of(&["tendril", "list"]), "list");
        assert_eq!(name_of(&["tendril", "list-elements"]), "list-elements");
        assert_eq!(name_of(&["tendril", "capture"]), "capture");
        assert_eq!(name_of(&["tendril", "run"]), "run");
        assert_eq!(name_of(&["tendril", "clipboard", "get"]), "clipboard");
        assert_eq!(name_of(&["tendril", "alias", "--name", "desk"]), "alias");
        assert_eq!(name_of(&["tendril", "update"]), "update");
        assert_eq!(name_of(&["tendril", "version"]), "version");
        assert_eq!(name_of(&["tendril", "mcp", "stdio"]), "mcp");
    }
}

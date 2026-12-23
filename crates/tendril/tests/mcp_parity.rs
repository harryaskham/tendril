mod common;

use common::CliHarness;
use serde_json::json;

#[test]
#[allow(clippy::too_many_lines)]
fn cli_and_mcp_stdio_return_equivalent_structured_payloads() {
    let harness = CliHarness::new();

    let cli_list = harness.cli_json(&["--json", "list"]);
    let mut cli_capture = harness.cli_json(&["--json", "--window", "window-1", "capture"]);
    let mut cli_run = harness.cli_json(&[
        "--json",
        "--window",
        "window-1",
        "run",
        r#"send("hello parity")"#,
    ]);

    let responses = harness.mcp_round_trip(&[
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "list",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "capture",
                "arguments": {
                    "window": "window-1"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "run",
                "arguments": {
                    "window": "window-1",
                    "input_definition": r#"send("hello parity")"#
                }
            }
        }),
    ]);

    assert_eq!(responses.len(), 5);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "tendril");

    let tool_names = responses[1]["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect::<Vec<_>>();
    assert_eq!(
        tool_names,
        vec![
            "list",
            "list_elements",
            "capture",
            "run",
            "clipboard_get",
            "clipboard_set",
            "permissions",
            "self_update_status",
            "self_update_check",
            "self_update_run",
            "feedback_report",
            "feedback_status"
        ]
    );

    assert_eq!(responses[2]["result"]["isError"], false);
    assert_eq!(responses[2]["result"]["structuredContent"], cli_list);

    assert_eq!(responses[3]["result"]["isError"], false);
    // The commands print a picture as base64; an MCP client gets it as an image instead.
    let picture = cli_capture["data"]
        .as_object_mut()
        .expect("capture data")
        .remove("image_base64")
        .expect("the command prints the picture");
    assert_eq!(responses[3]["result"]["structuredContent"], cli_capture);
    assert_eq!(responses[3]["result"]["content"][1]["type"], "image");
    assert_eq!(responses[3]["result"]["content"][1]["data"], picture);

    assert_eq!(responses[4]["result"]["isError"], false);
    let mcp_run = &responses[4]["result"]["structuredContent"];
    assert_eq!(mcp_run["data"]["execution_lock"]["enabled"], true);
    assert_eq!(mcp_run["data"]["execution_lock"]["acquired"], true);
    // CLI and MCP both exercise the default execution lock, but each call has
    // its own process-specific owner PID, token, and timing metadata. Normalize
    // the transient lock report before asserting the rest of the shared run
    // envelope stays byte-for-byte equivalent across surfaces.
    assert_eq!(cli_run["data"]["screen"]["summary"], "Nothing changed.");
    cli_run["data"]["screen"]["waited_ms"] = mcp_run["data"]["screen"]["waited_ms"].clone();
    cli_run["data"]["execution_lock"] = mcp_run["data"]["execution_lock"].clone();
    assert_eq!(mcp_run, &cli_run);
}

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Assistant Runs a Test

/* === Imports === */

// Standard Library Imports
use std::error::Error;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

// Third Party Imports
use harmos_protocol::host::PluginPlacement;
use harmos_protocol::host::PluginRemote;
use harmos_protocol::host::PluginState;
use harmos_protocol::host::PluginValue;
use harmos_protocol::host::plugin_placement;
use serde_json::Value;
use serde_json::json;
use tonic::transport::Endpoint;

// Local Imports
use super::client_runs_thermal_suite_over_grpc::HostProcess;
use dokime_client_internal::Client;
use dokime_mcp::Host;
use dokime_mcp::Key;
use dokime_mcp::Server;
use dokime_runtime::PluginProcess;

/* === Structs === */

/// What an MCP client sends, over plain HTTP.
struct Assistant {
    http: reqwest::Client,
    url: String,
    key: Key,
}

/* === Implementations === */

impl Assistant {
    async fn send(&self, method: &str, params: Value, header: (&str, &str)) -> reqwest::Result<reqwest::Response> {
        self.http
            .post(&self.url)
            .header("accept", "application/json, text/event-stream")
            .header(header.0, header.1)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .send()
            .await
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, Box<dyn Error>> {
        Ok(self.send(method, params, ("authorization", &self.key.authorization())).await?.error_for_status()?.json().await?)
    }

    /// The reply of one tool, or the reason it refused.
    async fn call(&self, tool: &str, arguments: Value) -> Result<Result<Value, String>, Box<dyn Error>> {
        let reply = self.request("tools/call", json!({"name": tool, "arguments": arguments})).await?;
        let text = reply["result"]["content"][0]["text"].as_str().ok_or_else(|| format!("{tool}: {reply}"))?;
        if reply["result"]["isError"] == true { Ok(Err(text.to_owned())) } else { Ok(Ok(serde_json::from_str(text)?)) }
    }
}

/* === Tests === */

#[test]
fn assistant_runs_a_test() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Building an HTTP Client Needs a TLS Provider, Even for Plain HTTP
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
            let root = super::support::tempdir()?;
            let settings = super::support::settings();
            let mut plugin = PluginProcess::start(&super::support::thermal_fixture()?, true, &settings.placement).await?;
            let process = HostProcess::start(root.path()).await?;
            let channel = Endpoint::from_shared(process.url.clone())?.connect().await?;
            let client = Client::from_channel(channel, super::support::client_settings())?;
            let placement = PluginPlacement {
                kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
            };
            let entry = client.plugins.create("thermal", placement, PluginValue { enabled: true }).await?;
            super::support::plugin_state(&client.plugins, entry, PluginState::Ready).await?;
            let connected = Arc::new(Mutex::new(Some(Host { client, context: Default::default() })));
            let current = connected.clone();
            let key = Key::load(&root.path().join("mcp.key"), |path, key| std::fs::write(path, key))?;
            let server = Server::start(0, key.clone(), Arc::new(move || current.lock().unwrap().clone())).await?;
            let assistant = Assistant {
                http: reqwest::Client::new(),
                url: server.url(),
                key,
            };

            // Only a Caller With the Key Is Admitted, and Never a Web Page
            let refused = assistant.send("tools/list", json!({}), ("authorization", "Bearer guess")).await?;
            assert_eq!(refused.status(), 401);
            let page = assistant.http.post(&assistant.url).header("authorization", assistant.key.authorization());
            let page = page.header("origin", "http://page.test").header("accept", "application/json, text/event-stream");
            assert_eq!(page.json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).send().await?.status(), 403);

            // The Tools Are the Offered Host Operations and the Plugin's Own, Without Secrets or Deletions
            let listed = assistant.request("tools/list", json!({})).await?;
            let tools = listed["result"]["tools"].as_array().ok_or("List Tools")?;
            let tool = |name: &str| tools.iter().find(|tool| tool["name"] == name);
            assert_eq!(tool("executions_get").unwrap()["annotations"]["readOnlyHint"], true);
            assert_eq!(tool("executions_stop").unwrap()["annotations"]["destructiveHint"], true);
            assert!(tool("executions_start").unwrap()["inputSchema"]["properties"]["request_id"].is_null());
            assert!(tool("thermal_echo").is_some());
            assert!(!tools.iter().any(|tool| {
                let name = tool["name"].as_str().unwrap();
                name.contains("secret") || name.contains("pairing") || name.contains("delete")
            }));
            assert!(assistant.call("secrets_list", json!({})).await?.is_err());

            // Plan, Start and Answer a Run
            let selection = json!({"suite_id": "thermal.thermal", "template_id": "thermal.thermal.cycle"});
            let planned = assistant.call("cases_create", json!({"plan": {"selections": [selection]}})).await??;
            let origins = json!([planned["cases"][0]["origin"]]);
            let created = assistant.call("cycles_create", json!({"origins": origins, "metadata": {"label": "Assistant"}})).await??;
            let cycle = &created["cycle"]["cycle_id"];
            let executions = assistant.call("executions_list", json!({"selection": {"cycle_ids": [cycle]}})).await??;
            let execution = &executions["executions"][0]["summary"]["execution_id"];
            assistant.call("executions_start", json!({"name": execution, "mode": "EXECUTION_MODE_AUTOMATIC"})).await??;
            let summary = loop {
                let open = assistant.call("prompts_list", json!({"execution_id": execution, "pending_only": true})).await??;
                if let Some(prompt) = open["prompts"].get(0) {
                    let answer = json!({"parent": prompt["prompt"]["prompt_id"], "choice": "Yes", "accepted": true});
                    assistant.call("prompts_answers_create", answer).await??;
                }
                let read = assistant.call("executions_get", json!({"name": execution})).await??;
                if read["execution"]["summary"]["state"] == "EXECUTION_STATE_SEALED" {
                    break read["execution"]["summary"].clone();
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            assert_eq!(summary["outcome"]["evaluated"]["status"], "RESULT_STATUS_PASSED");

            // Evidence Reads as Values, Not as Encoded Payloads
            let scope = json!({"execution_id": execution});
            let records = json!({"selection": {"scope": scope, "record_types": ["thermal.door"]}});
            assert_eq!(assistant.call("evidence_records_list", records).await??["records"][0]["payload"]["closed"], true);
            let samples = json!({"scope": scope, "streams": ["thermal.temperature"], "latest": true, "page": {"page_size": 1}});
            let samples = assistant.call("evidence_samples_list", samples).await??;
            assert!(samples["samples"][0]["values"]["values"]["celsius"]["number"].is_number());
            assert!(samples["samples"][0]["payload"].is_null());

            // A Refusal Says What to Correct
            assert!(assistant.call("cycles_get", json!({"nome": cycle})).await?.unwrap_err().contains("nome"));
            assert!(assistant.call("executions_stop", json!({"name": execution})).await?.unwrap_err().contains("Select an Active Run"));

            // Without a Host There Is Nothing to Call, and a Closed Interface Leaves Its Port
            *connected.lock().unwrap() = None;
            let lost = assistant.request("tools/list", json!({})).await?;
            assert_eq!(lost["error"]["message"], "Connect Dokime to a Host First");
            server.close().await?;
            assert!(assistant.request("tools/list", json!({})).await.is_err());
            process.close().await?;
            plugin.close().await?;
            Ok(())
        })
        .await?
    }))
}

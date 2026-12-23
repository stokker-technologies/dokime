/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Microsoft Fabric Sync Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::error::Error;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use harmos_protocol::model::{SettingValue, setting_value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// Local Imports
use dokime_protocol::host::{CycleWritable, ExecutionWritable, SyncSettings};
use dokime_runtime::{Host, PluginProcess};
use dokime_storage::ExecutionState;
use plugin_fabric_standin::Lake;

/* === Constants === */

/// The Lakehouse Folder Both Testers Sync Through, Below the Stand-In's Origin.
const FOLDER: &str = "Testing/Results.Lakehouse/Files/dokime";
/// The Landing Zone of the Mirrored Database Power BI Reads.
const ZONE: &str = "Testing/Results.MountedRelationalDatabase/Files/LandingZone";

/// How Long One Step May Take Before the Story Names It and Fails.
const STEP: Duration = Duration::from_secs(120);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// An HTTP Answer: Its Status Code and Where It Redirects.
struct Answer {
    status: u16,
    location: Option<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Wait Until `ready` Holds, Checking Again Each Tenth of a Second; Name the Step That Never Settled.
async fn eventually<F: Future<Output = Result<bool, Box<dyn Error>>>>(
    step: &str, mut ready: impl FnMut() -> F,
) -> Result<(), Box<dyn Error>> {
    let deadline = tokio::time::Instant::now() + STEP;
    while !ready().await? {
        if tokio::time::Instant::now() > deadline {
            return Err(format!("{step}: Still Waiting After {} s", STEP.as_secs()).into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Say Which Step the Story Is On, So a Stalled Run Shows Where It Stopped.
fn step(name: &str) {
    println!("step: {name}");
}

/// Open `url` as the Tester's Browser Would, Without Following a Redirect.
async fn open(url: &str) -> Result<Answer, Box<dyn Error>> {
    tokio::time::timeout(Duration::from_secs(30), fetch(url)).await.map_err(|_| format!("Open {url}: No Answer in 30 s"))?
}

async fn fetch(url: &str) -> Result<Answer, Box<dyn Error>> {
    let rest = url.strip_prefix("http://").ok_or("Open Link: Expect a Loopback http Link")?;
    let (authority, target) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let target = if target.starts_with('?') { format!("/{target}") } else { target.to_owned() };
    let mut stream = TcpStream::connect(authority).await?;
    let request =
        format!("GET {} HTTP/1.1\r\nhost: {authority}\r\nconnection: close\r\n\r\n", if target.is_empty() { "/" } else { &target });
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await?;
    let reply = String::from_utf8_lossy(&reply);
    let status = reply.split_whitespace().nth(1).and_then(|status| status.parse().ok()).ok_or("Open Link: Read the Status")?;
    let location = reply.lines().take_while(|line| !line.is_empty()).find_map(|line| {
        line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("location")).map(|(_, value)| value.trim().to_owned())
    });
    Ok(Answer { status, location })
}

/// Press a Button on the Fabric Page by Its Label.
async fn press(host: &Host, plugin: &str, label: &str) -> Result<dokime_protocol::model::PluginActionReply, Box<dyn Error>> {
    let page = host.plugin_page(plugin).await?.page.ok_or("Read Fabric Page: Compose the Page")?;
    let action = page
        .sections
        .iter()
        .flat_map(|section| &section.actions)
        .map(|action| action.metadata.clone().unwrap_or_default())
        .find(|metadata| metadata.label == label)
        .ok_or_else(|| format!("Read Fabric Page: Offer {label}"))?;
    Ok(host.act_on_plugin_page(plugin, &action.identifier).await?.reply.unwrap_or_default())
}

/// The Account Section's Status Line.
async fn account(host: &Host, plugin: &str) -> Result<(String, bool), Box<dyn Error>> {
    let page = host.plugin_page(plugin).await?;
    // The Account Section Comes Last on the Page.
    let status = page.statuses.into_iter().rev().find(|status| !status.summary.is_empty()).ok_or("Read Fabric Page: Report the Sign-In")?;
    Ok((status.summary, status.attention))
}

fn text(value: &str) -> SettingValue {
    SettingValue {
        value: Some(setting_value::Value::Text(value.into())),
    }
}

/* === Tests === */

#[test]
fn testers_sign_in_to_microsoft_fabric_and_sync_through_one_lakehouse() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // OneLake and Microsoft Sign-In Played by the Stand-In
            step("OneLake and Microsoft Sign-In Played by the Stand-In");
            let lake = Arc::new(Mutex::new(Lake::default()));
            let origin = plugin_fabric_standin::serve(lake.clone(), TcpListener::bind("127.0.0.1:0").await?)?;

            // Two Testers Each Run Dokime With the Fabric Plugin, Pointed at the Same Lakehouse Folder

            step("Two Testers Each Run Dokime With the Fabric Plugin, Pointed at the Same Lakehouse Folder");
            let settings = super::support::settings();
            let (first, second) = (super::support::tempdir()?, super::support::tempdir()?);
            let bench = Host::open(first.path(), settings.clone(), super::support::service_settings()).await?;
            let desk = Host::open(second.path(), settings.clone(), super::support::service_settings()).await?;
            let mut plugins = Vec::new();
            for host in [&bench, &desk] {
                let process =
                    PluginProcess::start_with_environment(&super::support::fabric_fixture()?, true, &settings.placement, &[]).await?;
                let entry = host.add_remote("fabric", process.endpoint()).await?;
                let values = HashMap::from([
                    ("store_url".to_owned(), text(&format!("{origin}/{FOLDER}"))),
                    ("tables_url".to_owned(), text(&format!("{origin}/{ZONE}"))),
                    ("tenant".to_owned(), text("contoso.com")),
                    ("client_id".to_owned(), text("dokime")),
                    ("authority".to_owned(), text(&origin)),
                    ("fabric_api".to_owned(), text(&origin)),
                ]);
                host.set_plugin_settings(&entry, values).await?;
                let (summary, attention) = account(host, &entry).await?;
                assert!(attention && summary.contains("Sign In"), "a tester who has not signed in is asked to: {summary}");
                plugins.push((process, entry));
            }
            let (bench_plugin, desk_plugin) = (plugins[0].1.clone(), plugins[1].1.clone());

            // The Bench Tester Signs In in the Browser: Approving Redirects Back to the Plugin

            step("The Bench Tester Signs In in the Browser: Approving Redirects Back to the Plugin");
            let reply = press(&bench, &bench_plugin, "Sign In").await?;
            let approve = reply.open_url.replacen("/authorize?", "/authorize/approve?", 1) + "&account=bench%40contoso.com";
            let approved = open(&approve).await?;
            assert_eq!(approved.status, 302);
            let returned = open(&approved.location.ok_or("Approve Sign-In: Redirect to the Plugin")?).await?;
            assert_eq!(returned.status, 200, "the plugin's loopback page finishes the sign-in");
            eventually("Bench Signs In", || async { Ok(account(&bench, &bench_plugin).await?.0 == "Signed in as bench@contoso.com") })
                .await?;

            // The Desk Tester Signs In With a Code Shown on the Page

            step("The Desk Tester Signs In With a Code Shown on the Page");
            let reply = press(&desk, &desk_plugin, "Sign In With a Code").await?;
            let code = reply.message.split_whitespace().nth(3).ok_or("Sign In With a Code: Show the Code")?.to_owned();
            let entered = open(&format!("{}/approve?user_code={code}&account=desk%40contoso.com", reply.open_url)).await?;
            assert_eq!(entered.status, 200);
            eventually("Desk Signs In With a Code", || async {
                Ok(account(&desk, &desk_plugin).await?.0 == "Signed in as desk@contoso.com")
            })
            .await?;

            // Both Hosts Offer the Lakehouse as Their Shared Store

            step("Both Hosts Offer the Lakehouse as Their Shared Store");
            for (host, plugin) in [(&bench, &bench_plugin), (&desk, &desk_plugin)] {
                eventually("Offer the Lakehouse", || async {
                    Ok(host.sync_status()?.stores.iter().any(|store| &store.plugin == plugin && store.label == "Microsoft Fabric"))
                })
                .await?;
            }

            // The Bench Seals an Execution, and Turning Sync On Brings It to the Desk Through OneLake

            step("The Bench Seals an Execution, and Turning Sync On Brings It to the Desk Through OneLake");
            let runner = bench.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            let origin_value = bench.materialize(&runner, "execution.execution.capture", super::support::parameters(21.0, 0, true)).await?;
            let cycle = bench.start_cycle(vec![origin_value], "Ada Lovelace").await?;
            let cycle_id = cycle.identifier.clone();
            let execution = cycle.executions[0].clone();
            let prompt = bench.next_prompt(&execution).await?;
            super::support::answer(&bench, &execution, prompt)?;
            cycle.wait().await?;
            let sealed = bench.execution(&execution)?;
            for (host, plugin) in [(&bench, &bench_plugin), (&desk, &desk_plugin)] {
                host.configure_sync(SyncSettings {
                    plugin: plugin.clone(),
                    interval_ms: 1000,
                })
                .await?;
            }
            eventually("Desk Imports the Execution", || async { Ok(desk.executions()?.contains(&execution)) }).await?;
            eventually("Desk Seals Its Copy", || async { Ok(desk.execution(&execution)?.state == ExecutionState::Sealed) }).await?;
            let copy = desk.execution(&execution)?;
            assert_eq!(copy.execution.outcome, sealed.execution.outcome);
            assert_eq!(copy.execution.provenance.expect("synced executions record where they ran").seal, sealed.seal);
            let summary = desk.execution_detail(&execution).await?.execution.and_then(|detail| detail.summary).unwrap_or_default();
            assert_eq!(
                (summary.operator, summary.machine),
                ("Ada Lovelace".into(), sealed.execution.machine.clone()),
                "every tester sees who ran it and where"
            );

            // The Lakehouse Holds the Bench's Archive and Ledger, and No Half-Written File

            step("The Lakehouse Holds the Bench's Archive and Ledger, and No Half-Written File");
            // The Bench Writes Its Ledger and Model Once Its Archive Is Shared, Which the Desk May Already Have Imported
            eventually("The Bench Shares Its Ledger", || async {
                let lake = lake.lock().map_err(|_| "Read the Stand-In")?;
                Ok(lake.files.keys().any(|name| name.starts_with(FOLDER) && name.ends_with("/ledger.binpb")))
            })
            .await?;
            {
                let lake = lake.lock().map_err(|_| "Read the Stand-In")?;
                let names = lake.files.keys().filter(|name| name.starts_with(FOLDER)).cloned().collect::<Vec<_>>();
                assert!(names.iter().any(|name| name.ends_with(&format!("/executions/{execution}.zip"))), "{names:?}");
                assert!(!names.iter().any(|name| name.ends_with(".partial")), "{names:?}");
            }

            // Power BI Gets a Row of the Bench's Execution in Each Table, With Each Table's Keys Declared

            step("Power BI Gets a Row of the Bench's Execution in Each Table, With Each Table's Keys Declared");
            {
                let lake = lake.lock().map_err(|_| "Read the Stand-In")?;
                let landed =
                    |table: &str| lake.files.get(&format!("{ZONE}/{table}/{execution}-{table}.parquet")).map(|file| file.visible.clone());
                for table in ["executions", "cycles", "steps", "parameters", "criteria", "checks"] {
                    let file =
                        landed(table).ok_or_else(|| format!("Land the {table} Table: {:?}", lake.files.keys().collect::<Vec<_>>()))?;
                    assert!(file.starts_with(b"PAR1") && file.ends_with(b"PAR1"), "{table} lands as one whole Parquet file");
                    let metadata = &lake.files.get(&format!("{ZONE}/{table}/_metadata.json")).ok_or("Declare the Keys")?.visible;
                    assert!(String::from_utf8_lossy(metadata).contains("keyColumns"), "{table} declares its keys");
                }
                let executions = landed("executions").unwrap_or_default();
                for value in [execution.as_str(), "Ada Lovelace", &sealed.execution.machine] {
                    assert!(executions.windows(value.len()).any(|window| window == value.as_bytes()), "the executions row holds {value}");
                }
                // Each Record Type Lands as Its Own Table, Each Field a Column Beside the Step It Was Recorded In
                let (name, attempts) = lake
                    .files
                    .iter()
                    .find(|(name, _)| name.starts_with(&format!("{ZONE}/record_")) && name.ends_with("attempt-0.parquet"))
                    .ok_or_else(|| format!("Land the Attempt Records: {:?}", lake.files.keys().collect::<Vec<_>>()))?;
                assert!(name.contains(&format!("/{execution}-record_")), "{name} names the execution");
                for value in ["execution_id", "step_id", "position", "value", "attempt"] {
                    assert!(attempts.visible.windows(value.len()).any(|window| window == value.as_bytes()), "attempt rows hold {value}");
                }
                let stream = format!("{ZONE}/stream_execution_reading/{execution}-stream_execution_reading-0.parquet");
                assert!(
                    lake.files.get(&stream).is_some_and(|file| file.visible.starts_with(b"PAR1")),
                    "each stream lands as its own table"
                );
                // Both Hosts Publish Edited Rows Right After the Ledger, So Another Publication May Be Staged Meanwhile
                let staged = |name: &String| name.contains(&format!("/Files/_dokime/{execution}-"));
                assert!(!lake.files.keys().any(staged), "staged files move into their table");

                // The Semantic Model Over Those Tables Reads Each Directly From OneLake and Relates It to Its Execution
                let model = lake
                    .items
                    .values()
                    .find(|item| item.kind == "semanticModels" && item.name == "Dokime")
                    .ok_or("Publish the Power BI Model")?;
                assert_eq!(model.workspace, "Testing");
                let definition = &model.parts["model.bim"]["model"];
                let tables = definition["tables"].as_array().ok_or("List the Model's Tables")?;
                let names = tables.iter().filter_map(|table| table["name"].as_str()).collect::<Vec<_>>();
                for table in ["executions", "cycles", "steps", "parameters", "criteria", "checks", "stream_execution_reading"] {
                    assert!(names.contains(&table), "the model holds {table}: {names:?}");
                }
                assert!(tables.iter().all(|table| table["partitions"][0]["mode"] == "directLake"), "every table reads from OneLake");
                let source = definition["expressions"][0]["expression"][1].as_str().unwrap_or_default();
                assert!(source.contains(&format!("{origin}/Testing/Results.MountedRelationalDatabase\"")), "{source}");
                let relationships = definition["relationships"].as_array().ok_or("Relate the Model's Tables")?;
                assert!(relationships.iter().any(|r| r["fromTable"] == "criteria" && r["toTable"] == "executions"));
                assert!(relationships.iter().any(|r| r["fromTable"] == "checks" && r["toTable"] == "executions"));
                assert!(relationships.iter().any(|r| r["fromTable"] == "executions" && r["toTable"] == "cycles"));
                assert!(!names.contains(&"reports"), "document layouts are no table to report on");

                // The Template's Document Draws as a Report Over That Model: Its Section a Page, Its Time Series a Line Chart
                let model_id = lake.items.iter().find(|(_, item)| item.name == "Dokime").map(|(id, _)| id.clone()).unwrap_or_default();
                let report =
                    lake.items.values().find(|item| item.kind == "reports" && item.name == "Execution Report").ok_or("Draw the Report")?;
                let binding = &report.parts["definition.pbir"]["datasetReference"]["byConnection"]["connectionString"];
                assert_eq!(binding.as_str(), Some(format!("semanticmodelid={model_id}").as_str()));
                assert_eq!(report.parts["definition/pages/page0/page.json"]["displayName"], "Measurements");
                let charts = report
                    .parts
                    .iter()
                    .filter(|(path, _)| path.ends_with("visual.json"))
                    .map(|(_, visual)| visual["visual"]["visualType"].clone())
                    .collect::<Vec<_>>();
                assert!(charts.contains(&serde_json::json!("slicer")) && charts.contains(&serde_json::json!("lineChart")), "{charts:?}");
            }

            // An Edit at the Desk Reaches the Bench Through the Lakehouse

            step("An Edit at the Desk Reaches the Bench Through the Lakehouse");
            let created = bench.cycle(&cycle_id).await?.cycle.and_then(|cycle| cycle.created_at);
            eventually("Desk Receives the Cycle", || async {
                Ok(desk.cycle(&cycle_id).await.is_ok_and(|read| read.cycle.and_then(|cycle| cycle.created_at) == created))
            })
            .await?;
            let renamed = CycleWritable {
                label: "Checked at the Desk".into(),
                ..desk.cycle(&cycle_id).await?.value.unwrap_or_default()
            };
            desk.edit_cycle(&cycle_id, renamed.clone()).await?;
            eventually("Bench Receives the Rename", || async {
                Ok(bench.cycle(&cycle_id).await?.value.unwrap_or_default().label == renamed.label)
            })
            .await?;

            eventually("Republish the Renamed Cycle", || async {
                let lake = lake.lock().map_err(|_| "Read the Stand-In")?;
                Ok(lake.files.iter().any(|(name, file)| {
                    name.starts_with(&format!("{ZONE}/cycles/edit-"))
                        && file.visible.windows(renamed.label.len()).any(|window| window == renamed.label.as_bytes())
                }))
            })
            .await?;

            // Each Archive Change Reaches the Host That Ran the Execution and Publishes a Fresh Power BI Row.
            let publications = || -> Result<usize, Box<dyn Error>> {
                let lake = lake.lock().map_err(|_| "Read the Stand-In")?;
                Ok(lake
                    .files
                    .iter()
                    .filter(|(name, file)| {
                        name.starts_with(&format!("{ZONE}/executions/edit-"))
                            && file.visible.windows(execution.len()).any(|window| window == execution.as_bytes())
                    })
                    .count())
            };
            for archived in [true, false] {
                let before = publications()?;
                let value = ExecutionWritable {
                    archived,
                    ..desk.execution_detail(&execution).await?.value.unwrap()
                };
                desk.edit_execution(&execution, value).await?;
                eventually("Republish the Archive Change", || async {
                    Ok(bench.execution_detail(&execution).await?.value.is_some_and(|v| v.archived == archived) && publications()? > before)
                })
                .await?;
            }

            // Signing Out Stops the Desk Reaching the Lakehouse and Says So

            step("Signing Out Stops the Desk Reaching the Lakehouse and Says So");
            press(&desk, &desk_plugin, "Sign Out").await?;
            let (summary, attention) = account(&desk, &desk_plugin).await?;
            assert!(attention && summary.contains("Sign In"), "{summary}");

            step("Shut Down");
            desk.shutdown().await?;
            bench.shutdown().await?;
            for (mut process, _) in plugins {
                process.close().await?;
            }
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}

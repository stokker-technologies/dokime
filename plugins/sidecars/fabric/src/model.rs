/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Power BI Semantic Model: Generated From the Tables the Landing Zone Holds, So Every Tester Publishes the Same One

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::time::Duration;

// Third Party Imports
use arrow_schema::DataType;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use parquet::arrow::parquet_to_arrow_schema;
use parquet::file::metadata::ParquetMetaDataReader;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

// Local Imports
use crate::entra::{FABRIC, SignIn, Tokens, unavailable};
use crate::onelake::{Folder, Location};
use crate::tables::ROW_MARKER;
use dokime::{Error, Result};

/* === Constants === */

/// The Shared Expression Every Table's Partition Reads Through.
const SOURCE: &str = "OneLake";
/// The Table Every Other Table Relates To by Its Execution.
const EXECUTIONS: &str = "executions";
/// How Often a Long-Running Fabric Operation Is Checked, a Second Apart, Before Sync Moves On and Tries Again Later.
const POLLS: u32 = 30;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Table of the Landing Zone and Its Columns With Their Power BI Data Types.
#[derive(Clone, Debug, PartialEq)]
pub struct Landed {
    pub name: String,
    pub columns: Vec<(String, &'static str)>,
}

/// Where Reporting Items Are Published: the Landing Zone's Workspace ID and Its Mirrored Database's OneLake URL.
pub struct Place {
    pub workspace: String,
    pub item: String,
}

/// The Fabric REST API, Called as One Signed-In Account.
pub struct Api<'a> {
    pub http: &'a reqwest::Client,
    pub tokens: &'a Tokens,
    pub sign_in: &'a SignIn,
    /// Normally `https://api.fabric.microsoft.com`.
    pub endpoint: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Items {
    #[serde(default)]
    value: Vec<Item>,
    #[serde(default)]
    continuation_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    display_name: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Api<'_> {
    /// The Workspace and Mirrored Database the Landing Zone Lies In, as IDs.
    pub async fn place(&self, zone: &Location) -> Result<Place> {
        let (onelake, workspace, item) = zone.item();
        let workspace = match guid(workspace) {
            true => workspace.to_owned(),
            false => self.find("v1/workspaces", workspace).await?.ok_or_else(|| missing("Workspace", workspace))?,
        };
        let database = item.strip_suffix(".MountedRelationalDatabase").unwrap_or(item);
        let database = match guid(database) {
            true => database.to_owned(),
            false => self
                .find(&format!("v1/workspaces/{workspace}/mirroredDatabases"), database)
                .await?
                .ok_or_else(|| missing("Mirrored Database", database))?,
        };
        Ok(Place {
            item: format!("{onelake}/{workspace}/{database}"),
            workspace,
        })
    }

    /// Create the Semantic Model Named `name` Over `tables`, or Replace Its Definition; Its ID.
    pub async fn model(&self, place: &Place, name: &str, tables: &[Landed]) -> Result<String> {
        let description = "Dokime test results, generated from the tables testers publish.";
        self.item(place, "semanticModels", name, description, parts(&definition(tables, &place.item))).await
    }

    /// Create the Report Named `name` From Its Definition Parts, or Replace Its Definition; Its ID.
    pub async fn report(&self, place: &Place, name: &str, parts: Value) -> Result<String> {
        self.item(place, "reports", name, "A Dokime document, drawn over the Dokime semantic model.", parts).await
    }

    async fn item(&self, place: &Place, kind: &str, name: &str, description: &str, parts: Value) -> Result<String> {
        let items = format!("v1/workspaces/{}/{kind}", place.workspace);
        if let Some(item) = self.find(&items, name).await? {
            self.send(Method::POST, &format!("{items}/{item}/updateDefinition"), json!({ "definition": parts })).await?;
            return Ok(item);
        }
        self.send(Method::POST, &items, json!({ "displayName": name, "description": description, "definition": parts })).await?;
        self.find(&items, name).await?.ok_or_else(|| missing(kind, name))
    }

    /// The ID of the Item Named `name` That `path` Lists, Across Pages.
    async fn find(&self, path: &str, name: &str) -> Result<Option<String>> {
        let mut token = None::<String>;
        loop {
            let page = match &token {
                Some(token) => format!("{path}?continuationToken={}", crate::entra::encode(token)),
                None => path.to_owned(),
            };
            let response = self.call(Method::GET, &self.url(&page), None).await?;
            let items = success(response, "List Microsoft Fabric Items").await?.json::<Items>().await.map_err(read)?;
            if let Some(item) = items.value.into_iter().find(|item| item.display_name == name) {
                return Ok(Some(item.id));
            }
            match items.continuation_token.filter(|token| !token.is_empty()) {
                Some(next) => token = Some(next),
                None => return Ok(None),
            }
        }
    }

    /// Send a Change, Following It to the End When Fabric Runs It as a Long-Running Operation.
    async fn send(&self, method: Method, path: &str, body: Value) -> Result<()> {
        let response = success(self.call(method, &self.url(path), Some(&body)).await?, "Publish the Power BI Model").await?;
        if response.status() != StatusCode::ACCEPTED {
            return Ok(());
        }
        let Some(location) = response.headers().get("location").and_then(|value| value.to_str().ok()).map(str::to_owned) else {
            return Ok(());
        };
        for _ in 0..POLLS {
            let response = success(self.call(Method::GET, &location, None).await?, "Publish the Power BI Model").await?;
            let wait = response.headers().get("retry-after").and_then(|value| value.to_str().ok()?.parse::<u64>().ok()).unwrap_or(1);
            let state = response.json::<Value>().await.map_err(read)?;
            match state["status"].as_str().unwrap_or_default() {
                "Succeeded" => return Ok(()),
                "Failed" => {
                    let message = state["error"]["message"].as_str().unwrap_or("No Reason Given");
                    return Err(Error::Invalid(format!("Publish the Power BI Model: Microsoft Fabric Refused It: {message}")));
                }
                _ => tokio::time::sleep(Duration::from_secs(wait.min(1))).await,
            }
        }
        Err(unavailable("Publish the Power BI Model: Microsoft Fabric Is Still Working on It; It Is Tried Again Later".into()))
    }

    /// Send One Call, Signing In Again Once if Fabric Refuses the Current Token.
    async fn call(&self, method: Method, url: &str, body: Option<&Value>) -> Result<reqwest::Response> {
        for attempt in 0..2 {
            let token = self.tokens.token(self.http, self.sign_in, FABRIC).await?;
            let mut request = self.http.request(method.clone(), url).bearer_auth(token);
            if let Some(body) = body {
                request = request.header("content-type", "application/json").body(body.to_string());
            }
            let response = request
                .send()
                .await
                .map_err(|source| unavailable(format!("Reach the Microsoft Fabric API: Check the Network: {source}")))?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                self.tokens.forget().await;
                continue;
            }
            return Ok(response);
        }
        unreachable!("the second attempt always returns")
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.endpoint.trim_end_matches('/'))
    }
}

/* === Public Functions === */

/// Every Table in the Landing Zone `zone` Under `folder`, Read From the Footer of Its Newest Parquet File.
pub async fn landed(folder: &Folder<'_>, zone: &str) -> Result<Vec<Landed>> {
    let mut newest = BTreeMap::<String, (String, u64)>::new();
    let mut token = String::new();
    loop {
        let page = folder.list(&format!("{zone}/"), &token).await?;
        for file in page.files {
            let Some((table, name)) = file.path.strip_prefix(&format!("{zone}/")).and_then(|path| path.split_once('/')) else { continue };
            // Publications Are Named by Their Execution, Whose ID Sorts by Time.
            if name.ends_with(".parquet") && !name.contains('/') && newest.get(table).is_none_or(|(path, _)| path < &file.path) {
                newest.insert(table.into(), (file.path.clone(), file.length));
            }
        }
        if page.next_page_token.is_empty() {
            break;
        }
        token = page.next_page_token;
    }
    let mut tables = Vec::new();
    for (table, (path, length)) in newest {
        let tail = folder.read(&path, length.saturating_sub(8), 8).await?;
        let footer = match tail.as_slice() {
            [a, b, c, d, b'P', b'A', b'R', b'1'] => u64::from(u32::from_le_bytes([*a, *b, *c, *d])),
            _ => return Err(Error::Invalid(format!("Publish the Power BI Model: Read {path} as Parquet"))),
        };
        let bytes = folder.read(&path, length.saturating_sub(8 + footer), u32::try_from(footer).unwrap_or(u32::MAX)).await?;
        tables.push(Landed {
            name: table,
            columns: columns(&bytes).map_err(|source| Error::Invalid(format!("Publish the Power BI Model: Read {path}: {source}")))?,
        });
    }
    Ok(tables)
}

/// The Model's TMSL Definition: Each Table Read Directly From OneLake, Every Table Related to Its Execution and Each
/// Execution to Its Cycle.
pub fn definition(tables: &[Landed], item: &str) -> Value {
    let named =
        |name: &str, column: &str| tables.iter().any(|table| table.name == name && table.columns.iter().any(|(own, _)| own == column));
    let mut relationships = Vec::new();
    for table in tables.iter().filter(|table| table.name != EXECUTIONS) {
        if named(&table.name, "execution_id") && named(EXECUTIONS, "execution_id") {
            relationships.push((table.name.as_str(), "execution_id", EXECUTIONS, "execution_id"));
        }
    }
    if named(EXECUTIONS, "cycle_id") && named("cycles", "cycle_id") {
        relationships.push((EXECUTIONS, "cycle_id", "cycles", "cycle_id"));
    }
    let tables = tables
        .iter()
        .map(|table| {
            let columns = table
                .columns
                .iter()
                .map(|(name, kind)| {
                    let mut column = json!({ "name": name, "dataType": kind, "sourceColumn": name });
                    if *kind != "double" && *kind != "int64"
                        || name.ends_with("_id")
                        || matches!(name.as_str(), "ordinal" | "position" | "sequence")
                    {
                        column["summarizeBy"] = json!("none");
                    }
                    column
                })
                .collect::<Vec<_>>();
            json!({
                "name": table.name,
                "columns": columns,
                "partitions": [{
                    "name": table.name,
                    "mode": "directLake",
                    "source": { "type": "entity", "entityName": table.name, "schemaName": "dbo", "expressionSource": SOURCE },
                }],
            })
        })
        .collect::<Vec<_>>();
    let relationships = relationships
        .into_iter()
        .map(|(from, column, to, key)| json!({ "name": format!("{from}_{column}_{to}"), "fromTable": from, "fromColumn": column, "toTable": to, "toColumn": key }))
        .collect::<Vec<_>>();
    json!({
        "compatibilityLevel": 1604,
        "model": {
            "culture": "en-US",
            "defaultPowerBIDataSourceVersion": "powerBI_V3",
            "expressions": [{
                "name": SOURCE,
                "kind": "m",
                "expression": [
                    "let",
                    format!("    Source = AzureStorage.DataLake(\"{item}\", [HierarchicalNavigation=true])"),
                    "in",
                    "    Source",
                ],
            }],
            "tables": tables,
            "relationships": relationships,
        },
    })
}

/* === Private Functions === */

/// The Definition Parts Fabric Takes: the Model in TMSL and Its Properties.
fn parts(model: &Value) -> Value {
    let properties = json!({
        "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/semanticModel/definitionProperties/1.0.0/schema.json",
        "version": "5.0",
        "settings": { "qnaEnabled": false },
    });
    let part =
        |path: &str, value: &Value| json!({ "path": path, "payload": STANDARD.encode(value.to_string()), "payloadType": "InlineBase64" });
    json!({ "parts": [part("model.bim", model), part("definition.pbism", &properties)] })
}

/// The Columns a Parquet Footer Declares, in Power BI Data Types; the Row Marker and Kinds Power BI Lacks Are Left Out.
fn columns(footer: &[u8]) -> std::result::Result<Vec<(String, &'static str)>, parquet::errors::ParquetError> {
    let metadata = ParquetMetaDataReader::decode_metadata(footer)?;
    let file = metadata.file_metadata();
    let schema = parquet_to_arrow_schema(file.schema_descr(), file.key_value_metadata())?;
    Ok(schema
        .fields()
        .iter()
        .filter(|field| field.name() != ROW_MARKER)
        .filter_map(|field| {
            let kind = match field.data_type() {
                DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => "string",
                DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64 => "int64",
                DataType::Float32 | DataType::Float64 => "double",
                DataType::Boolean => "boolean",
                DataType::Timestamp(..) | DataType::Date32 | DataType::Date64 => "dateTime",
                _ => return None,
            };
            Some((field.name().clone(), kind))
        })
        .collect())
}

/// Whether an Item Is Named by Its GUID Rather Than Its Display Name.
fn guid(name: &str) -> bool {
    name.len() == 36
        && name
            .char_indices()
            .all(|(index, letter)| if matches!(index, 8 | 13 | 18 | 23) { letter == '-' } else { letter.is_ascii_hexdigit() })
}

async fn success(response: reqwest::Response, action: &str) -> Result<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let detail = response.text().await.unwrap_or_default();
    let detail = detail.lines().next().unwrap_or_default().chars().take(300).collect::<String>();
    let message = format!("{action}: Microsoft Fabric Answered {status} {detail}");
    Err(match status {
        StatusCode::TOO_MANY_REQUESTS => unavailable(message),
        status if status.is_server_error() => unavailable(message),
        _ => Error::Invalid(message),
    })
}

fn missing(kind: &str, name: &str) -> Error {
    Error::Invalid(format!("Publish the Power BI Model: Find the {kind} {name} in Microsoft Fabric, or Check the Account Can See It"))
}

fn read(source: reqwest::Error) -> Error {
    unavailable(format!("Read the Microsoft Fabric Answer: {source}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{Landed, definition, guid};

    #[test]
    fn tables_relate_to_their_execution_and_cycle() {
        let table = |name: &str, columns: &[(&str, &'static str)]| Landed {
            name: name.into(),
            columns: columns.iter().map(|(name, kind)| ((*name).into(), *kind)).collect(),
        };
        let tables = [
            table("cycles", &[("cycle_id", "string")]),
            table("executions", &[("execution_id", "string"), ("cycle_id", "string")]),
            table("stream_psu", &[("execution_id", "string"), ("sequence", "int64"), ("volts", "double")]),
        ];
        let model = definition(&tables, "https://onelake.dfs.fabric.microsoft.com/w/d");
        let relationships = model["model"]["relationships"].as_array().unwrap();
        let pairs = relationships.iter().map(|r| (r["fromTable"].as_str().unwrap(), r["toTable"].as_str().unwrap())).collect::<Vec<_>>();
        assert_eq!(pairs, [("stream_psu", "executions"), ("executions", "cycles")]);
        let stream = &model["model"]["tables"][2];
        assert_eq!(stream["partitions"][0]["mode"], "directLake");
        assert_eq!(stream["columns"][1]["summarizeBy"], "none", "keys are never summed");
        assert!(stream["columns"][2].get("summarizeBy").is_none(), "measurements keep the default sum");
        assert!(model["model"]["expressions"][0]["expression"][1].as_str().unwrap().contains("/w/d\""));
        assert!(guid("5b218778-e7a5-4d73-8187-f10824047715") && !guid("Testing"));
    }
}

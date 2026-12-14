/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Power BI Reports: Each Dokime Document's Layout Drawn as a PBIR Report Over the Semantic Model

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use arrow_array::cast::AsArray;
use arrow_ipc::reader::StreamReader;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

// Local Imports
use crate::model::Landed;
use crate::onelake::Folder;
use dokime::{Error, Result};

/* === Constants === */

const SCHEMAS: &str = "https://developer.microsoft.com/json-schemas/fabric/item/report";
const WIDTH: f64 = 1280.0;
/// The Execution Slicer Across the Top of Every Page.
const SLICER: f64 = 72.0;
/// Visuals Sit Two to a Row Below the Slicer.
const CELL: (f64, f64) = (620.0, 320.0);
const GAP: f64 = 13.0;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Document Layout Kept in the Shared Store.
pub struct Kept {
    pub identifier: String,
    pub label: String,
    pub layout: Value,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The PBIR Definition Parts of a Report Bound to the Semantic Model `model`, With a Page per Layout Page; Visuals Over
/// Tables or Columns the Model Lacks Are Left Out, and So Are Pages Left Empty.
pub fn definition(layout: &Value, tables: &[Landed], model: &str) -> Value {
    let mut parts = vec![
        part(
            "definition.pbir",
            &json!({
                "$schema": format!("{SCHEMAS}/definitionProperties/2.0.0/schema.json"),
                "version": "4.0",
                "datasetReference": { "byConnection": { "connectionString": format!("semanticmodelid={model}") } },
            }),
        ),
        part(
            "definition/version.json",
            &json!({ "$schema": format!("{SCHEMAS}/definition/versionMetadata/1.0.0/schema.json"), "version": "2.0.0" }),
        ),
        part(
            "definition/report.json",
            &json!({ "$schema": format!("{SCHEMAS}/definition/report/3.1.0/schema.json"), "themeCollection": {} }),
        ),
    ];
    let sliced = tables.iter().any(|table| table.name == "executions");
    let mut order = Vec::new();
    for (index, page) in layout["pages"].as_array().into_iter().flatten().enumerate() {
        let visuals = page["visuals"].as_array().into_iter().flatten().filter_map(|visual| query(visual, tables)).collect::<Vec<_>>();
        if visuals.is_empty() {
            continue;
        }
        let page_name = format!("page{index}");
        let rows = visuals.len().div_ceil(2) as f64;
        let height = (SLICER + GAP + rows * (CELL.1 + GAP)).max(720.0);
        let label = page["label"].as_str().filter(|label| !label.is_empty()).map_or_else(|| format!("Page {}", index + 1), str::to_owned);
        parts.push(part(
            &format!("definition/pages/{page_name}/page.json"),
            &json!({
                "$schema": format!("{SCHEMAS}/definition/page/2.0.0/schema.json"),
                "name": page_name,
                "displayName": label,
                "displayOption": "FitToWidth",
                "height": height,
                "width": WIDTH,
            }),
        ));
        let slicer = (
            "slicer",
            None,
            json!({ "Values": { "projections": [projection(&column("executions", "execution_id"), "executions.execution_id", "execution_id")] } }),
        );
        let placed = sliced.then_some(slicer).into_iter().chain(visuals);
        for (number, (kind, title, state)) in placed.enumerate() {
            let position = match number {
                0 if kind == "slicer" => {
                    json!({ "x": GAP, "y": GAP, "z": 0, "width": WIDTH - 2.0 * GAP, "height": SLICER - GAP, "tabOrder": 0 })
                }
                _ => {
                    let cell = number - usize::from(sliced);
                    let (column, row) = ((cell % 2) as f64, (cell / 2) as f64);
                    json!({
                        "x": GAP + column * (CELL.0 + GAP),
                        "y": SLICER + GAP + row * (CELL.1 + GAP),
                        "z": number,
                        "width": CELL.0,
                        "height": CELL.1,
                        "tabOrder": number,
                    })
                }
            };
            let mut visual = json!({ "visualType": kind, "query": { "queryState": state }, "drillFilterOtherVisuals": true });
            if let Some(title) = title.filter(|title: &String| !title.is_empty()) {
                visual["visualContainerObjects"] = json!({
                    "title": [{ "properties": {
                        "show": { "expr": { "Literal": { "Value": "true" } } },
                        "text": { "expr": { "Literal": { "Value": format!("'{}'", title.replace('\'', "''")) } } },
                    } }],
                });
            }
            let name = format!("visual{number}");
            parts.push(part(
                &format!("definition/pages/{page_name}/visuals/{name}/visual.json"),
                &json!({
                    "$schema": format!("{SCHEMAS}/definition/visualContainer/2.0.0/schema.json"),
                    "name": name,
                    "position": position,
                    "visual": visual,
                }),
            ));
        }
        order.push(page_name);
    }
    parts.push(part(
        "definition/pages/pages.json",
        &json!({
            "$schema": format!("{SCHEMAS}/definition/pagesMetadata/1.0.0/schema.json"),
            "pageOrder": order,
            "activePageName": order.first(),
        }),
    ));
    json!({ "parts": parts })
}

/// Each Row of a Published `reports` Table as Its Report ID and the Layout File Kept for It.
pub fn layouts(stream: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let invalid = |source: &dyn std::fmt::Display| Error::Invalid(format!("Keep the Report Layouts: {source}"));
    let mut kept = Vec::new();
    for batch in StreamReader::try_new(stream, None).map_err(|source| invalid(&source))? {
        let batch = batch.map_err(|source| invalid(&source))?;
        let text = |name: &str| batch.column_by_name(name).and_then(|column| column.as_string_opt::<i32>().cloned());
        let (Some(identifiers), Some(labels), Some(layouts)) = (text("report_id"), text("label"), text("layout")) else {
            return Err(invalid(&"Name Each Report, Its Label and Its Layout"));
        };
        for row in 0..batch.num_rows() {
            let layout = serde_json::from_str::<Value>(layouts.value(row)).map_err(|source| invalid(&source))?;
            let file = json!({ "identifier": identifiers.value(row), "label": labels.value(row), "layout": layout });
            kept.push((identifiers.value(row).to_owned(), file.to_string().into_bytes()));
        }
    }
    Ok(kept)
}

/// A Report ID as a File Name: Letters, Digits, Dashes and Underscores.
pub fn file_name(identifier: &str) -> String {
    identifier.chars().map(|letter| if letter.is_ascii_alphanumeric() || letter == '-' { letter } else { '_' }).collect()
}

/// Every Layout Kept Under `folder`'s `directory`, in File Order.
pub async fn kept(folder: &Folder<'_>, directory: &str) -> Result<Vec<Kept>> {
    let mut files = Vec::new();
    let mut token = String::new();
    loop {
        let page = folder.list(&format!("{directory}/"), &token).await?;
        files.extend(page.files.into_iter().filter(|file| file.path.ends_with(".json")));
        if page.next_page_token.is_empty() {
            break;
        }
        token = page.next_page_token;
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    let mut kept = Vec::new();
    for file in files {
        let bytes = folder.read(&file.path, 0, u32::try_from(file.length).unwrap_or(u32::MAX)).await?;
        let value = serde_json::from_slice::<Value>(&bytes)
            .map_err(|source| Error::Invalid(format!("Draw the Power BI Reports: Read {}: {source}", file.path)))?;
        kept.push(Kept {
            identifier: value["identifier"].as_str().unwrap_or_default().to_owned(),
            label: value["label"].as_str().unwrap_or_default().to_owned(),
            layout: value["layout"].clone(),
        });
    }
    Ok(kept)
}

/* === Private Functions === */

/// A Layout Visual as a Power BI Visual Type, Title and Query State, When the Model Holds What It Shows.
fn query(visual: &Value, tables: &[Landed]) -> Option<(&'static str, Option<String>, Value)> {
    let table = tables.iter().find(|table| visual["table"].as_str() == Some(table.name.as_str()))?;
    let has = |name: &str| table.columns.iter().any(|(own, _)| own == name);
    let name = table.name.as_str();
    let title = visual["label"].as_str().map(str::to_owned);
    let field = |column: &str| projection(&self::column(name, column), &format!("{name}.{column}"), column);
    let average = |column: &str| {
        projection(&aggregate(&self::column(name, column), 1), &format!("Avg({name}.{column})"), &format!("Average of {column}"))
    };
    let ys = visual["y"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|y| has(y)).collect::<Vec<_>>();
    match visual["kind"].as_str()? {
        "line" => {
            let x = visual["x"].as_str().filter(|x| has(x))?;
            (!ys.is_empty()).then(|| {
                let y = ys.iter().map(|y| average(y)).collect::<Vec<_>>();
                ("lineChart", title, json!({ "Category": { "projections": [field(x)] }, "Y": { "projections": y } }))
            })
        }
        "scatter" => {
            let x = visual["x"].as_str().filter(|x| has(x))?;
            let key = ["sequence", "position"].into_iter().find(|key| has(key))?;
            let y = ys.first()?;
            Some((
                "scatterChart",
                title,
                json!({
                    "Category": { "projections": [field(key)] },
                    "X": { "projections": [average(x)] },
                    "Y": { "projections": [average(y)] },
                }),
            ))
        }
        "table" => {
            let shown =
                table.columns.iter().filter(|(column, _)| column != "execution_id").map(|(column, _)| field(column)).collect::<Vec<_>>();
            (!shown.is_empty()).then(|| ("tableEx", title, json!({ "Values": { "projections": shown } })))
        }
        "card" => {
            let column = visual["column"].as_str().filter(|column| has(column))?;
            let (function, word) = match visual["aggregate"].as_str()? {
                "sum" => (0, "Sum"),
                "average" => (1, "Avg"),
                "min" => (3, "Min"),
                "max" => (4, "Max"),
                "count" => (5, "Count"),
                "median" => (6, "Median"),
                "deviation" => (7, "StandardDeviation"),
                _ => return None,
            };
            let value = projection(&aggregate(&self::column(name, column), function), &format!("{word}({name}.{column})"), column);
            Some(("card", title, json!({ "Values": { "projections": [value] } })))
        }
        _ => None,
    }
}

fn column(table: &str, column: &str) -> Value {
    json!({ "Column": { "Expression": { "SourceRef": { "Entity": table } }, "Property": column } })
}

fn aggregate(field: &Value, function: u8) -> Value {
    json!({ "Aggregation": { "Expression": field, "Function": function } })
}

fn projection(field: &Value, query: &str, native: &str) -> Value {
    json!({ "field": field, "queryRef": query, "nativeQueryRef": native, "active": true })
}

fn part(path: &str, value: &Value) -> Value {
    json!({ "path": path, "payload": STANDARD.encode(value.to_string()), "payloadType": "InlineBase64" })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde_json::{Value, json};

    use super::definition;
    use crate::model::Landed;

    #[test]
    fn layouts_draw_as_pbir_over_the_model() {
        let table = |name: &str, columns: &[(&str, &'static str)]| Landed {
            name: name.into(),
            columns: columns.iter().map(|(name, kind)| ((*name).into(), *kind)).collect(),
        };
        let tables = [
            table("executions", &[("execution_id", "string")]),
            table("stream_psu", &[("execution_id", "string"), ("sequence", "int64"), ("source_time", "dateTime"), ("volts", "double")]),
        ];
        let layout = json!({ "pages": [
            { "label": "Power", "visuals": [
                { "kind": "line", "label": "Supply", "table": "stream_psu", "x": "source_time", "y": ["volts", "missing"] },
                { "kind": "table", "label": "Gone", "table": "record_gone" },
                { "kind": "scatter", "label": "Drift", "table": "stream_psu", "x": "source_time", "y": ["volts"] },
                { "kind": "table", "label": "Samples", "table": "stream_psu" },
                { "kind": "card", "label": "Peak", "table": "stream_psu", "column": "volts", "aggregate": "max" },
            ] },
            { "label": "Empty", "visuals": [{ "kind": "line", "table": "stream_gone", "x": "source_time", "y": ["a"] }] },
        ] });
        let parts = definition(&layout, &tables, "model-1");
        let decoded = parts["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                let payload = STANDARD.decode(part["payload"].as_str().unwrap()).unwrap();
                (part["path"].as_str().unwrap().to_owned(), serde_json::from_slice::<Value>(&payload).unwrap())
            })
            .collect::<Vec<_>>();
        let find = |path: &str| decoded.iter().find(|(own, _)| own == path).map(|(_, value)| value.clone()).unwrap();
        assert_eq!(find("definition.pbir")["datasetReference"]["byConnection"]["connectionString"], "semanticmodelid=model-1");
        assert_eq!(find("definition/pages/pages.json")["pageOrder"], json!(["page0"]), "a page with nothing to show is left out");
        let line = find("definition/pages/page0/visuals/visual1/visual.json");
        assert_eq!(line["visual"]["visualType"], "lineChart");
        let y = &line["visual"]["query"]["queryState"]["Y"]["projections"];
        assert_eq!(y.as_array().unwrap().len(), 1, "columns the model lacks are left out");
        assert_eq!(y[0]["queryRef"], "Avg(stream_psu.volts)");
        let slicer = find("definition/pages/page0/visuals/visual0/visual.json");
        assert_eq!(slicer["visual"]["visualType"], "slicer");
        let kinds = (2..5)
            .map(|number| find(&format!("definition/pages/page0/visuals/visual{number}/visual.json"))["visual"]["visualType"].clone())
            .collect::<Vec<_>>();
        assert_eq!(kinds, [json!("scatterChart"), json!("tableEx"), json!("card")], "a visual over a missing table is left out");
    }
}

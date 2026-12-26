/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Payloads as Readable Values

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports
use dokime_client_internal::{ExecutionsSchemasGetOptions, PageRequest};
use dokime_presentation::records::Schemas;
use dokime_protocol::host::evidence::RecordsListResponse;
use prost::Message;
use serde_json::Value;
use tonic::Status;

// Local Imports
use crate::{Host, tools};

/* === Public Functions === */

/// Replaces the encoded payloads of an evidence reply: a record's becomes its fields, and a sample's goes, since its values are beside it.
pub(crate) async fn read(host: &Host, operation: &str, reply: &[u8], value: &mut Value) -> Result<(), Status> {
    match operation {
        "evidence.Samples/List" => entries(value, "samples").for_each(|sample| {
            sample.as_object_mut().and_then(|sample| sample.remove("payload"));
        }),
        "evidence.Records/List" => {
            let reply = RecordsListResponse::decode(reply).map_err(|error| Status::internal(error.to_string()))?;
            let mut schemas = HashMap::new();
            for (record, value) in reply.records.iter().zip(entries(value, "records")) {
                let execution = record.scope.as_ref().and_then(|scope| scope.execution_id.clone()).unwrap_or_default();
                if !schemas.contains_key(&execution) {
                    let contracts = contracts(host, &execution).await?;
                    schemas.insert(execution.clone(), contracts);
                }
                if let Ok(payload) = schemas[&execution].decode(record)
                    && let Ok(payload) = tools::json(&payload)
                {
                    value["payload"] = payload;
                }
            }
            // A Reader Who Wants the Newest Record Sets latest
            value.as_object_mut().and_then(|value| value.remove("last"));
        }
        _ => {}
    }
    Ok(())
}

/* === Private Functions === */

/// The record contracts an execution froze when it was admitted.
async fn contracts(host: &Host, execution: &str) -> Result<Schemas, Status> {
    let mut pages = Vec::new();
    let mut options = ExecutionsSchemasGetOptions {
        context: host.context.clone(),
        ..Default::default()
    };
    loop {
        let page = host.client.executions.schemas.get_with(execution, options).await?;
        let token = page.next_page_token.clone();
        let at = page.resolved_at.clone();
        pages.push(page);
        if token.is_empty() {
            return Schemas::new(&pages).map_err(Status::internal);
        }
        options = ExecutionsSchemasGetOptions {
            at,
            page: Some(PageRequest { page_token: token, ..Default::default() }),
            context: host.context.clone(),
        };
    }
}

fn entries<'a>(value: &'a mut Value, name: &str) -> impl Iterator<Item = &'a mut Value> {
    value.get_mut(name).and_then(Value::as_array_mut).into_iter().flatten()
}

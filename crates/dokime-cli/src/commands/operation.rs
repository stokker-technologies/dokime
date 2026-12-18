/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Discover and Invoke Host Operations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{io::Read, path::PathBuf, sync::Arc};
use tonic::Status;

// Third Party Imports
use prost::Message;

// Local Imports
use dokime::{Callers, DiscoveredOperation, Visibility};
use dokime_client_internal::{InvocationsCreateOptions, OperationsGetOptions, OperationsListOptions};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Call an Operation With a JSON Request.
    Call {
        #[arg(help = "Operation Identifier")]
        operation: String,

        #[arg(long, required_unless_present = "input_file", conflicts_with = "input_file", help = "Typed Request as Protobuf JSON")]
        json: Option<String>,

        #[arg(long, required_unless_present = "json", help = "Read the Typed Request From This Protobuf JSON File")]
        input_file: Option<PathBuf>,
    },

    /// Show an Operation's Declaration.
    Show {
        #[arg(help = "Operation Identifier")]
        operation: String,

        #[arg(long, help = "Print the Result as JSON")]
        json: bool,
    },

    /// List the Operations Clients Can Call.
    List {
        #[arg(long, help = "Print the Result as JSON")]
        json: bool,
    },
}

/* === Traits === */

/* === Implementations === */

impl Command {
    pub fn action(&self) -> &'static str {
        match self {
            Self::Call { .. } => "Call Operation",
            Self::List { .. } => "List Operations",
            Self::Show { .. } => "Show Operation",
        }
    }
}

/* === Public Functions === */

pub(crate) async fn run(command: Command, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    let client = settings.sdk(endpoint).await?;
    match command {
        Command::Call { operation, json, input_file } => {
            let discovered = find(&client, &operation, &settings).await?;
            let contract = discovered.contract.ok_or("Operation Has No Contract")?;
            if contract.visibility != Visibility::Public as i32 {
                return Err(tonic::Status::permission_denied(format!("{operation}: Public Visibility Required")).into());
            }
            if !matches!(Callers::try_from(contract.callers), Ok(Callers::Clients | Callers::All)) {
                return Err(tonic::Status::permission_denied(format!("{operation}: Client Caller Required")).into());
            }
            let protobuf = contract.protobuf.ok_or_else(|| format!("{operation}: No Protobuf Contract Is Available"))?;
            if protobuf.input.is_some() || protobuf.output.is_some() {
                return Err(crate::error::Error::Invalid(format!("{operation}: Use a Typed Streaming Client for This Contract")));
            }
            let pool = prost_reflect::DescriptorPool::decode(protobuf.descriptors.as_slice())
                .map_err(|error| format!("Decode {operation} Contract: {error}"))?;
            let descriptor = pool.get_message_by_name(&protobuf.request).ok_or("Operation Has No Request Descriptor")?;
            let response = pool.get_message_by_name(&protobuf.response).ok_or("Operation Has No Response Descriptor")?;
            let mut bytes = json.unwrap_or_default().into_bytes();
            if let Some(path) = input_file {
                std::fs::File::open(path)?.take(settings.retained_bytes.get() as u64 + 1).read_to_end(&mut bytes)?;
            }
            if bytes.len() > settings.retained_bytes.get() {
                return Err(crate::error::Error::Capacity(format!("{operation}: Select a Smaller JSON Request or Raise retained_bytes")));
            }
            let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
            let request = prost_reflect::DynamicMessage::deserialize(descriptor, &mut deserializer)
                .map_err(|error| crate::error::Error::Invalid(format!("{operation}: Correct the Typed JSON Request: {error}")))?;
            deserializer
                .end()
                .map_err(|error| crate::error::Error::Invalid(format!("{operation}: Correct the Typed JSON Request: {error}")))?;
            let reply = client
                .invocations
                .create_with(
                    operation.clone(),
                    contract.fingerprint,
                    request.encode_to_vec(),
                    InvocationsCreateOptions { context: settings.context()? },
                )
                .await?;
            if reply.len() > settings.retained_bytes.get() {
                return Err(crate::error::Error::Capacity(format!("{operation}: Response Exceeds retained_bytes")));
            }
            let reply = prost_reflect::DynamicMessage::decode(response, reply.as_slice())?;
            crate::output::print(&reply, true)
        }
        Command::Show { operation, json } => {
            let discovered = find(&client, &operation, &settings).await?;
            let contract = discovered.contract.as_ref().ok_or("Operation Has No Contract")?;
            let mut value = crate::output::value(&discovered)?;
            if let Some(protobuf) = &contract.protobuf {
                let pool = prost_reflect::DescriptorPool::decode(protobuf.descriptors.as_slice())
                    .map_err(|error| format!("Decode {operation} Contract: {error}"))?;
                let request = pool.get_message_by_name(&protobuf.request).ok_or("Operation Has No Request Descriptor")?;
                let response = pool.get_message_by_name(&protobuf.response).ok_or("Operation Has No Response Descriptor")?;
                value["request_shape"] = shape(request);
                value["response_shape"] = shape(response);
            }
            if json {
                println!("{}", serde_json::to_string(&value)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&value)?);
            }
            Ok(())
        }
        Command::List { json } => {
            let operations = client.operations.list_with(OperationsListOptions { context: settings.context()? }).await?;
            let operations = operations.iter().map(crate::output::value).collect::<crate::Result<Vec<_>>>()?;
            let value = serde_json::json!({"operations": operations});
            if json {
                println!("{}", serde_json::to_string(&value)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&value)?);
            }
            Ok(())
        }
    }
}

/* === Private Functions === */

async fn find(
    client: &dokime_client_internal::Client, operation: &str, settings: &crate::settings::Settings,
) -> crate::Result<DiscoveredOperation> {
    let result = client.operations.get_with(operation, OperationsGetOptions { context: settings.context()? }).await;
    result.map_err(|source| {
        let mut status = Status::new(source.code(), format!("Discover {operation}: {source}"));
        status.set_source(Arc::new(source));
        status.into()
    })
}

fn shape(message: prost_reflect::MessageDescriptor) -> serde_json::Value {
    let fields = message
        .fields()
        .map(|field| {
            let kind = match field.kind() {
                prost_reflect::Kind::Message(message) => message.full_name().to_owned(),
                prost_reflect::Kind::Enum(value) => value.full_name().to_owned(),
                scalar => format!("{scalar:?}").to_lowercase(),
            };
            serde_json::json!({"name": field.name(), "json_name": field.json_name(), "number": field.number(),
            "type": kind, "repeated": field.is_list(), "map": field.is_map(), "presence": field.supports_presence()})
        })
        .collect::<Vec<_>>();
    serde_json::json!({"message": message.full_name(), "fields": fields})
}

/* === Tests === */

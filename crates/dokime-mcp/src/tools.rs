/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Operations as Tools

/* === Imports === */

// Third Party Imports
use dokime_client_internal::{InvocationsCreateOptions, OperationsGetOptions, OperationsListOptions};
use harmos_protocol::model::{Callers, DiscoveredOperation, Visibility};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, FieldDescriptor, Kind, MessageDescriptor, SerializeOptions};
use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use tonic::Status;

// Local Imports
use crate::{Host, payloads, schema};

/* === Constants === */

const PRODUCT: &str = "dokime.host.v1.";

/// The longest tool name clients accept.
const NAME_CHARACTERS: usize = 64;

/// A larger reply would fill an assistant's context, so a read that exceeds it asks for less instead.
const READ_BYTES: usize = 256 * 1024;

/// What an assistant may do with the host. Secrets, pairings, plugin installs, settings and deletions stay with the operator.
const OFFERED: &[(&str, Effect, &str)] = {
    use Effect::{Change, Read, Stop};
    &[
        ("Status/Get", Read, "Read the host's identity, version and health, including each plugin's."),
        ("status.Logs/List", Read, "List the host's log entries. Give page.page_size and page.max_bytes, both above zero."),
        ("Suites/List", Read, "List the test suites with their templates and parameters."),
        ("Suites/Get", Read, "Read one suite by its id."),
        (
            "Cases/Create",
            Change,
            "Turn templates and parameter values into test cases. Each selection names a suite_id and template_id; every parameter takes a list of values and each combination becomes one case. A parameter left out keeps its default. Set validate_only to check without saving.",
        ),
        ("Cases/List", Read, "List the cases of a cycle, given as parent."),
        (
            "Cycles/Create",
            Change,
            "Create a cycle from the origin of each case Cases/Create returned, with a metadata.label. Set continue_automatically to start its executions right away. They all run at the same time, so leave it off when cases share equipment and start each with Executions/Start once the one before has ended.",
        ),
        ("Cycles/List", Read, "List the test cycles."),
        ("Cycles/Get", Read, "Read one cycle by its id, including its executions."),
        ("Cycles/Seal", Change, "Finish a cycle for good. Its evidence becomes read-only."),
        (
            "Executions/Create",
            Change,
            "Add executions of existing cases to the cycle given as parent, for example to run a case again. Each takes a case_id and a new UUID as execution_id.",
        ),
        (
            "Executions/Start",
            Change,
            "Start an execution on the connected equipment. EXECUTION_MODE_AUTOMATIC runs every step; EXECUTION_MODE_INTERACTIVE waits for a command before each one.",
        ),
        ("Executions/Stop", Stop, "Stop a running execution. Its cleanup still runs and its evidence is kept."),
        ("Executions/List", Read, "List executions with their states and outcomes."),
        (
            "Executions/Get",
            Read,
            "Read one execution by its id, with its state, outcome, progress and streams. Call it again to follow a run until its state is EXECUTION_STATE_SEALED.",
        ),
        ("Executions/Parameters", Read, "Read an execution's inputs or outputs."),
        ("Executions/Steps", Read, "Read an execution's steps and criteria."),
        (
            "executions.Commands/Create",
            Change,
            "Run the next step, a chosen step or the rest of an interactive execution, given as parent. command_id is a new UUID.",
        ),
        ("Prompts/List", Read, "List the questions executions ask the operator. Set pending_only for the open ones."),
        ("Prompts/Get", Read, "Read one prompt by its id, with its fields and choices."),
        (
            "prompts.Answers/Create",
            Change,
            "Answer the prompt given as parent: choice picks one of its choices, or values fills its fields; accepted false cancels it. The answer is recorded as evidence, so only give one the operator told you.",
        ),
        (
            "evidence.Samples/List",
            Read,
            "Read measured samples of the named streams. Set latest for the newest ones and page.page_size to limit them.",
        ),
        (
            "Evidence/Statistics",
            Read,
            "Read minimum, maximum, mean, deviation and percentiles of one field of a stream. Prefer it to reading many samples.",
        ),
        (
            "evidence.Records/List",
            Read,
            "Read captured records, such as device log lines. Set latest for the newest ones and page.page_size to limit them.",
        ),
        ("evidence.HealthEvents/List", Read, "List what went wrong with an execution's streams and sources."),
        ("evidence.Traceability/Get", Read, "Read the versions, serial numbers and revisions recorded with an execution."),
        ("evidence.Notes/List", Read, "List the operator notes of a cycle, case or execution."),
        ("evidence.Notes/Create", Change, "Add a note to a cycle, case or execution."),
        ("content.Artifacts/List", Read, "List the files kept with a cycle or execution."),
    ]
};

/* === Structs === */

/// One operation the host admits, resolved to its request and response messages.
struct Operation {
    id: String,
    fingerprint: Vec<u8>,
    description: String,
    effect: Option<Effect>,
    request: MessageDescriptor,
    response: MessageDescriptor,
}

/* === Enums === */

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Read,
    Change,
    /// Ends work in progress, which clients confirm more carefully.
    Stop,
}

/* === Implementations === */

impl Operation {
    /// Plugin operations a client may call are offered as they are; of the host's own only the `OFFERED` ones.
    fn admit(discovered: DiscoveredOperation) -> Option<Self> {
        let contract = discovered.contract?;
        let (effect, description) = match contract.id.strip_prefix(PRODUCT) {
            Some(own) => OFFERED.iter().find(|(id, ..)| *id == own).map(|(_, effect, text)| (Some(*effect), (*text).to_owned()))?,
            // Harmos' Own Services Are Not Test Operations
            None if contract.id.starts_with("harmos.") => return None,
            None => (None, contract.description),
        };
        let callable = contract.visibility == Visibility::Public as i32
            && matches!(Callers::try_from(contract.callers), Ok(Callers::Clients | Callers::All));
        let protobuf = contract.protobuf.filter(|protobuf| callable && protobuf.input.is_none() && protobuf.output.is_none())?;
        let pool = DescriptorPool::decode(protobuf.descriptors.as_slice()).ok()?;
        Some(Self {
            fingerprint: contract.fingerprint,
            description,
            effect,
            request: pool.get_message_by_name(&protobuf.request)?,
            response: pool.get_message_by_name(&protobuf.response)?,
            id: contract.id,
        })
        .filter(|operation| name(&operation.id).len() <= NAME_CHARACTERS)
    }

    fn tool(&self) -> Tool {
        let input = schema::object(&self.request, |field| self.hides(field));
        let mut annotations = ToolAnnotations::new();
        if let Some(effect) = self.effect {
            annotations.read_only_hint = Some(effect == Effect::Read);
            annotations.destructive_hint = Some(effect == Effect::Stop);
        }
        Tool::new(name(&self.id), self.description.clone(), input).with_annotations(annotations)
    }

    /// Storage positions and request identities mean nothing to an assistant; the host defaults or `call` fills them.
    fn hides(&self, field: &FieldDescriptor) -> bool {
        self.effect.is_some() && (field.name() == "request_id" || position(field))
    }

    async fn call(&self, host: &Host, arguments: JsonObject) -> Result<String, Status> {
        let internal = |error: String| Status::internal(format!("Read the Reply: {error}"));
        let invalid = |error: String| Status::invalid_argument(format!("Correct the Arguments: {error}"));
        let mut request = DynamicMessage::deserialize(self.request.clone(), serde_json::Value::Object(arguments))
            .map_err(|error| invalid(error.to_string()))?;
        if self.effect.is_some() && request.get_field_by_name("request_id").is_some_and(|value| value.as_str() == Some("")) {
            request.set_field_by_name("request_id", prost_reflect::Value::String(uuid::Uuid::now_v7().to_string()));
        }
        let options = InvocationsCreateOptions { context: host.context.clone() };
        let reply =
            host.client.invocations.create_with(self.id.clone(), self.fingerprint.clone(), request.encode_to_vec(), options).await?;
        let mut message = DynamicMessage::decode(self.response.clone(), reply.as_slice()).map_err(|error| internal(error.to_string()))?;
        if self.effect.is_some() {
            for field in self.response.fields().filter(position) {
                message.clear_field(&field);
            }
        }
        let mut value = json(&message).map_err(|error| internal(error.to_string()))?;
        if let Some(own) = self.id.strip_prefix(PRODUCT) {
            payloads::read(host, own, &reply, &mut value).await?;
        }
        let text = value.to_string();
        if self.effect == Some(Effect::Read) && text.len() > READ_BYTES {
            return Err(Status::resource_exhausted(format!(
                "The Reply Has {} KiB: Select Less or Set a Smaller page.page_size",
                text.len() / 1024
            )));
        }
        Ok(text)
    }
}

/* === Public Functions === */

/// Every tool the connected host offers now; plugins add and remove theirs as they come and go.
pub(crate) async fn list(host: &Host) -> Result<Vec<Tool>, Status> {
    let mut tools = operations(host).await?.iter().map(Operation::tool).collect::<Vec<_>>();
    tools.sort_by(|left, right| left.name.cmp(&right.name));
    tools.dedup_by(|left, right| left.name == right.name);
    Ok(tools)
}

pub(crate) async fn call(host: &Host, tool: &str, arguments: JsonObject) -> Result<String, Status> {
    let own = OFFERED.iter().map(|(id, ..)| format!("{PRODUCT}{id}")).find(|id| name(id) == tool);
    let operation = match own {
        Some(id) => {
            let options = OperationsGetOptions { context: host.context.clone() };
            Operation::admit(host.client.operations.get_with(id, options).await?)
        }
        None => operations(host).await?.into_iter().find(|operation| name(&operation.id) == tool),
    };
    operation
        .ok_or_else(|| Status::not_found(format!("{tool}: List the Tools Again; This Host Does Not Offer It")))?
        .call(host, arguments)
        .await
}

pub(crate) fn json(message: &DynamicMessage) -> serde_json::Result<serde_json::Value> {
    message.serialize_with_options(serde_json::value::Serializer, &SerializeOptions::new().use_proto_field_name(true))
}

/* === Private Functions === */

async fn operations(host: &Host) -> Result<Vec<Operation>, Status> {
    let options = OperationsListOptions { context: host.context.clone() };
    Ok(host.client.operations.list_with(options).await?.into_iter().filter_map(Operation::admit).collect())
}

/// `dokime.host.v1.prompts.Answers/Create` is `prompts_answers_create`, and `bench.psu.set` is `bench_psu_set`.
fn name(id: &str) -> String {
    let id = id.strip_prefix(PRODUCT).unwrap_or(id);
    let mut name = String::with_capacity(id.len() + 4);
    for character in id.chars() {
        if character.is_ascii_uppercase() && name.ends_with(|last: char| last.is_ascii_lowercase()) {
            name.push('_');
        }
        name.push(if character.is_ascii_alphanumeric() { character.to_ascii_lowercase() } else { '_' });
    }
    name
}

fn position(field: &FieldDescriptor) -> bool {
    matches!(field.kind(), Kind::Message(message)
        if matches!(message.full_name(), "harmos.model.v1.Position" | "harmos.model.v1.ReadCut" | "harmos.model.v1.Receipt"))
}

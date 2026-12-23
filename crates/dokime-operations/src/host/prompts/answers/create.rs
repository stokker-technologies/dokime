/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompts Answers Create

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::PromptResponse;
use dokime_protocol::host::PromptsCreateResponse;
use dokime_protocol::host::prompts::AnswersCreateRequest;
use dokime_protocol::host::prompts::AnswersCreateResponse;
use dokime_protocol::model::MapValue;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.prompts.Answers/Create";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: AnswersCreateRequest) -> Result<AnswersCreateResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let fingerprint = crate::host::paging::bytes(&request);
        let execution = request
            .parent
            .split_once('/')
            .ok_or_else(|| Error::Invalid("Create Prompt Answer: Select Its Returned Prompt Identity".into()))?
            .0;
        if let Some((saved, receipt)) = context.host.store().requested_evidence(execution, ID, &request.request_id, &fingerprint)? {
            let answer = PromptsCreateResponse::decode(saved.payload.as_slice())?;
            return Ok(AnswersCreateResponse {
                answer: Some(PromptResponse {
                    prompt_id: request.parent,
                    choice: answer.choice,
                    responder: answer.responder,
                    submitted_at: answer.submitted_at,
                    accepted: answer.accepted,
                    values: Some(MapValue { values: answer.values }),
                }),
                receipt: Some(receipt),
            });
        }
        let view = crate::host::prompts::catalog::view(context, &request.parent)?;
        if view.response.is_some() {
            return Err(Error::Precondition("Answer Prompt: Inspect the Already Recorded Answer with GetPrompt".into()));
        }
        let (execution, question) = crate::host::projection::pending(context, &request.parent)?;
        // A Cancelled Prompt Keeps No Values.
        let (choice, values) = if request.accepted {
            let definition = question.definition.clone().unwrap_or_default();
            let given = request.values.unwrap_or_default().values;
            (request.choice.clone(), crate::host::prompts::validation::submitted(&definition, &request.choice, given)?)
        } else {
            Default::default()
        };
        let receipt = context
            .host
            .record_answer(
                &execution,
                &request.request_id,
                &fingerprint,
                PromptsCreateResponse {
                    prompt: question.prompt,
                    choice,
                    accepted: request.accepted,
                    values,
                    responder: "local".into(),
                    submitted_at: Some(crate::host::projection::timestamp(context.host.now_ns())),
                },
            )
            .await?;
        let answer = crate::host::prompts::catalog::view(context, &request.parent)?.response;
        Ok(AnswersCreateResponse { answer, receipt: Some(receipt) })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(AnswersCreateRequest, AnswersCreateResponse, context, "dokime.host.v1.prompts", "Answers", "Create");

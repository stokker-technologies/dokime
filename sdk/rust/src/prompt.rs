/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompt

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports

// Local Imports
use crate::wire::host::PromptsCreateResponse;
use crate::wire::model::{ParameterExpression, PromptDefinition, parameter_expression, value};
use crate::{Classification, Error, Metadata, Parameters, Result};

/* === Constants === */

/// The Code of the Error a Cancelled Prompt Raises.
pub const PROMPT_CANCELLED: &str = "prompt_cancelled";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/// A form for the operator, declared by `#[derive(dokime::Prompt)]`; `ctx.prompt(Inspection { .. }, None)` opens it with
/// these values and returns the ones submitted.
pub trait Prompt: Parameters {
    #[doc(hidden)]
    const IDENTIFIER: Option<&'static str>;
    #[doc(hidden)]
    const LABEL: &'static str;
    #[doc(hidden)]
    const DESCRIPTION: &'static str;
}

/* === Implementations === */

/* === Public Functions === */

/// The Form as the Host Shows It, Opening With the Values `prompt` Holds.
pub(crate) fn form<P: Prompt>(prompt: P, description: Option<&str>) -> PromptDefinition {
    let mut values = HashMap::new();
    prompt.write(&mut values);
    let mut fields = P::declare();
    for field in &mut fields {
        let stated = field.metadata.as_ref().and_then(|metadata| values.remove(&metadata.identifier));
        let stated = stated.filter(|stated| !matches!(stated.kind, None | Some(value::Kind::Null(_))));
        field.expression = stated.map(|stated| ParameterExpression {
            kind: Some(parameter_expression::Kind::Literal(stated)),
        });
    }
    let identifier = P::IDENTIFIER.map_or_else(|| crate::authoring::code_name::<P>(true), Into::into);
    PromptDefinition {
        metadata: Some(Metadata::new(identifier, P::LABEL)),
        message: description.unwrap_or(P::DESCRIPTION).into(),
        fields,
        ..Default::default()
    }
}

/// A Question and the Choices That Answer It.
pub(crate) fn question(text: &str, choices: &[&str]) -> PromptDefinition {
    PromptDefinition {
        metadata: Some(Metadata::new("question", text)),
        message: text.into(),
        choices: choices.iter().map(|choice| (*choice).into()).collect(),
        ..Default::default()
    }
}

/// The Answer the Operator Gave, or the Error a Cancelled Prompt Raises.
pub(crate) fn answered(label: &str, answer: PromptsCreateResponse) -> Result<PromptsCreateResponse> {
    if answer.accepted {
        return Ok(answer);
    }
    Err(Error::failure(
        Classification::Permanent,
        PROMPT_CANCELLED,
        format!("Prompt {label}: The Operator Cancelled It"),
        "Run the Step Again to Answer It",
    ))
}

/* === Private Functions === */

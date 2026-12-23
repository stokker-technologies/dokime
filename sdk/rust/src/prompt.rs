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

// Third Party Imports

// Local Imports
use crate::{AnswerRule, EvidenceCondition, Metadata, PromptAction, PromptArchetype, PromptField, wire::model};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// An operator prompt; compose it with `..Prompt::new(identifier, label, message)`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub identifier: String,
    pub label: String,
    pub message: String,
    pub archetype: PromptArchetype,
    pub fields: Vec<PromptField>,
    pub actions: Vec<PromptAction>,
    pub rules: Vec<AnswerRule>,
    pub condition: Option<EvidenceCondition>,
}

/// A prompt as asked during an execution: a declared template prompt, or an ad hoc question.
#[derive(Clone)]
pub struct Question {
    pub(crate) definition: model::Prompt,
    pub(crate) declared: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Prompt {
    pub fn of<H: Fn() -> Self>(_: H, label: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(crate::authoring::code_name::<H>(false), label, message)
    }

    pub fn new(identifier: impl Into<String>, label: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            identifier: identifier.into(),
            label: label.into(),
            message: message.into(),
            ..Self::default()
        }
    }
}

impl From<Prompt> for model::Prompt {
    fn from(prompt: Prompt) -> Self {
        Self {
            metadata: Some(Metadata {
                identifier: prompt.identifier,
                label: prompt.label,
                ..Default::default()
            }),
            message: prompt.message,
            archetype: prompt.archetype as i32,
            fields: prompt.fields,
            actions: prompt.actions,
            rules: prompt.rules,
            condition: prompt.condition,
            ..Default::default()
        }
    }
}

impl From<Prompt> for Question {
    fn from(prompt: Prompt) -> Self {
        Self {
            definition: prompt.into(),
            declared: true,
        }
    }
}

impl From<&Prompt> for Question {
    fn from(prompt: &Prompt) -> Self {
        prompt.clone().into()
    }
}

impl From<&str> for Question {
    fn from(text: &str) -> Self {
        let prompt = Prompt {
            archetype: PromptArchetype::Choice,
            actions: vec![PromptAction::new("0", "OK")],
            ..Prompt::new("question", text, text)
        };
        Self {
            definition: prompt.into(),
            declared: false,
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

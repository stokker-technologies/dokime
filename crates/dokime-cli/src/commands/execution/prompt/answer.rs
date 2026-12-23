/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Answer a Pending Operator Prompt

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime_client_internal::{PromptInstance, PromptsAnswersCreateOptions, PromptsGetOptions, PromptsListOptions};
use dokime_presentation::cycle;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Reuse This Identity When Retrying the Same Mutation")]
    request_id: Option<String>,

    #[arg(help = "Execution Identifier")]
    execution: String,

    #[arg(long, help = "Prompt Identifier; Defaults to the Execution's Pending Prompt")]
    prompt: Option<String>,

    #[arg(long, help = "Label or Identifier of the Chosen Action, Such as Yes")]
    action: String,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    let client = settings.sdk(endpoint).await?;
    let prompt = match args.prompt {
        Some(identifier) => {
            let options = PromptsGetOptions {
                context: settings.context()?,
                ..Default::default()
            };
            client.prompts.get_with(identifier, options).await?.prompt.and_then(|view| view.prompt)
        }
        None => {
            let mut pending = client
                .prompts
                .list_with(
                    args.execution,
                    true,
                    PromptsListOptions {
                        context: settings.context()?,
                        ..Default::default()
                    },
                )
                .await?;
            if pending.prompts.len() != 1 {
                return Err("Answer Prompt: Supply --prompt When There Is Not Exactly One Pending Prompt".into());
            }
            pending.prompts.remove(0).prompt
        }
    }
    .ok_or("Answer Prompt: Missing Prompt Identity")?;
    let action = action(&prompt, &args.action)?;
    let accepted = !cycle::withdraws(&action);
    let options = PromptsAnswersCreateOptions {
        context: settings.context()?,
        request_id: Some(settings.request_id(args.request_id)?),
    };
    let value = client.prompts.answers.create_with(prompt.prompt_id, action, Default::default(), accepted, options).await?;
    crate::output::print(&value, args.json)
}

/* === Private Functions === */

/// An Exact Identifier Wins; Otherwise the Label an Operator Reads, in Any Case, Names the Action.
fn action(prompt: &PromptInstance, chosen: &str) -> crate::Result<String> {
    let actions = prompt.definition.as_ref().map(|definition| definition.actions.as_slice()).unwrap_or_default();
    let found = actions
        .iter()
        .find(|action| action.identifier == chosen)
        .or_else(|| actions.iter().find(|action| action.label.eq_ignore_ascii_case(chosen)));
    found.map(|action| action.identifier.clone()).ok_or_else(|| {
        let labels: Vec<_> = actions.iter().map(|action| action.label.as_str()).collect();
        crate::error::Error::Invalid(format!("Choose One of {}", labels.join(", ")))
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::action;
    use dokime::{Prompt, PromptAction};
    use dokime_client_internal::PromptInstance;

    #[test]
    fn actions_answer_to_their_label_and_identifier() -> crate::Result<()> {
        let choice = |identifier: &str, label: &str| PromptAction {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        };
        let prompt = PromptInstance {
            definition: Some(Prompt {
                actions: vec![choice("0", "Yes"), choice("1", "No"), choice("2", "0")],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(action(&prompt, "no")?, "1");
        assert_eq!(action(&prompt, "0")?, "0");
        assert!(action(&prompt, "Maybe").unwrap_err().to_string().ends_with("Yes, No, 0"));
        Ok(())
    }
}

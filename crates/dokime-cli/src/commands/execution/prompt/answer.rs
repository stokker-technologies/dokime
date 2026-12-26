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
use dokime_client_internal::{PromptsAnswersCreateOptions, PromptsGetOptions, PromptsListOptions};
use dokime_protocol::model::{MapValue, Null, Value, ValueList, value::Kind};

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

    #[arg(long, help = "Label of the Chosen Answer When the Prompt Offers Choices")]
    choice: Option<String>,

    #[arg(long = "value", value_name = "NAME=VALUE", value_parser = value, help = "Answer One Field; the Others Keep the Value the Form Opened With")]
    values: Vec<(String, Value)>,

    #[arg(long, conflicts_with_all = ["choice", "values"], help = "Cancel the Prompt, Which Fails the Step Unless It Handles That")]
    cancel: bool,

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
    let choices = prompt.definition.map(|definition| definition.choices).unwrap_or_default();
    let chosen = choice(&choices, args.choice.unwrap_or_default());
    let options = PromptsAnswersCreateOptions {
        context: settings.context()?,
        request_id: Some(settings.request_id(args.request_id)?),
    };
    let values = MapValue {
        values: args.values.into_iter().collect(),
    };
    let value = client.prompts.answers.create_with(prompt.prompt_id, chosen, values, !args.cancel, options).await?;
    crate::output::print(&value, args.json)
}

/* === Private Functions === */

/// The offered choice an operator named in any case; the host refuses a name that fits none or several.
fn choice(offered: &[String], chosen: String) -> String {
    let named: Vec<_> = offered.iter().filter(|offered| offered.to_lowercase() == chosen.to_lowercase()).collect();
    match named[..] {
        [only] => only.clone(),
        _ => chosen,
    }
}

/// Read `count=3`, `passed=true`, `loads=[1, 2]` or `note=Any Text`.
fn value(argument: &str) -> Result<(String, Value), String> {
    let (name, text) = argument.split_once('=').ok_or("Write the Answer as NAME=VALUE")?;
    let read = serde_json::from_str(text).ok().and_then(scalar).unwrap_or_else(|| Kind::Text(text.into()));
    Ok((name.into(), Value { kind: Some(read) }))
}

fn scalar(json: serde_json::Value) -> Option<Kind> {
    Some(match json {
        serde_json::Value::Null => Kind::Null(Null {}),
        serde_json::Value::Bool(value) => Kind::Boolean(value),
        serde_json::Value::Number(value) => value
            .as_i64()
            .map(Kind::Integer)
            .or_else(|| value.as_u64().map(Kind::UnsignedInteger))
            .or_else(|| value.as_f64().map(Kind::Number))?,
        serde_json::Value::String(value) => Kind::Text(value),
        serde_json::Value::Array(values) => Kind::List(ValueList {
            values: values.into_iter().map(|value| Some(Value { kind: Some(scalar(value)?) })).collect::<Option<_>>()?,
        }),
        serde_json::Value::Object(_) => return None,
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::choice;

    #[test]
    fn a_choice_answers_in_any_case_unless_case_alone_tells_two_apart() {
        let offered = ["Yes", "No", "a", "A"].map(str::to_owned);
        for (chosen, sent) in [("no", "No"), ("A", "A"), ("maybe", "maybe")] {
            assert_eq!(choice(&offered, chosen.into()), sent);
        }
    }
}

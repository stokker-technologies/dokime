/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Run a Template to Its Seal in One Call

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

// Third Party Imports

// Local Imports
use super::reconnect::Reconnect;
use super::{Case, Client, Execution, PromptsAnswersCreateOptions, PromptsWatchOptions, handles::invalid, mutations};
use crate::wire::model::{MapValue, PromptDefinition, Value};
use crate::{Error, Parameters, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// How [`Client::run_with`] Replies to the Operator Prompts Its Cases Ask.
#[derive(Default)]
pub struct RunOptions {
    pub answers: Answers,
}

/* === Enums === */

/// Replies by a prompt's text or label, as in `Answers::Named([("Continue?".into(), PromptAnswer::Choice("Yes".into()))].into())`,
/// or from a function. A prompt without a reply stops the run, and a name no prompt asked for is an error at its end.
pub enum Answers {
    Named(HashMap<String, PromptAnswer>),
    From(Arc<dyn Fn(&PromptDefinition) -> PromptAnswer + Send + Sync>),
}

/// One Reply to an Operator Prompt.
#[derive(Clone, Debug, PartialEq)]
pub enum PromptAnswer {
    Choice(String),
    /// The Fields to Change by Name; Every Other One Keeps What the Step Prefilled.
    Fields(HashMap<String, Value>),
    Cancel,
}

/* === Traits === */

/* === Implementations === */

impl Default for Answers {
    fn default() -> Self {
        Self::Named(HashMap::new())
    }
}

impl Client {
    /// Run one case to its seal in a cycle of its own, as in `run::<LoadSweepTestTemplate>(SweepParameters { .. })`.
    ///
    /// The value `()` states no parameter. A prompt stops the run with an error; [`Client::run_with`] takes the replies.
    pub async fn run<T: 'static>(&self, case: impl Parameters) -> Result<Execution> {
        self.run_with::<T>(case, RunOptions::default()).await
    }

    pub async fn run_with<T: 'static>(&self, case: impl Parameters, options: RunOptions) -> Result<Execution> {
        let cases = self.cases().create::<T>([case]).await?;
        if cases.len() != 1 {
            return Err(invalid(
                "Run Template",
                &format!("This Selection Makes {} Cases; Use run_all, Which Returns Every Execution", cases.len()),
            ));
        }
        Ok(run(self, &cases, options.answers).await?.remove(0))
    }

    /// Run every case one after another in one cycle and return their sealed executions in case order.
    pub async fn run_all<T: 'static>(&self, cases: impl IntoIterator<Item = impl Parameters>) -> Result<Vec<Execution>> {
        self.run_all_with::<T>(cases, RunOptions::default()).await
    }

    pub async fn run_all_with<T: 'static>(
        &self, cases: impl IntoIterator<Item = impl Parameters>, options: RunOptions,
    ) -> Result<Vec<Execution>> {
        let cases = self.cases().create::<T>(cases).await?;
        run(self, &cases, options.answers).await
    }
}

/* === Public Functions === */

/* === Private Functions === */

async fn run(client: &Client, cases: &[Case], answers: Answers) -> Result<Vec<Execution>> {
    let mut asked = HashSet::new();
    let cycle = client.cycle(cases.first().map_or("", Case::label)).await?;
    let mut executions = Vec::with_capacity(cases.len());
    for case in cases {
        let execution = cycle.execution(case).await?;
        complete(&execution, &answers, &mut asked).await?;
        executions.push(execution);
    }
    cycle.seal().await?;
    if let Answers::Named(named) = &answers {
        let mut unasked = named.keys().filter(|name| !asked.contains(*name)).map(String::as_str).collect::<Vec<_>>();
        unasked.sort_unstable();
        if !unasked.is_empty() {
            let names = unasked.join(", ");
            return Err(invalid("Answer Prompts", &format!("No Prompt Asked {names}; Name Each Answer After Its Prompt's Text or Label")));
        }
    }
    Ok(executions)
}

async fn complete(execution: &Execution, answers: &Answers, asked: &mut HashSet<String>) -> Result<()> {
    let running = async {
        let mut progress = execution.run();
        while progress.next().await?.is_some() {}
        execution.seal().await.map(drop)
    };
    tokio::pin!(running);
    let unanswered = tokio::select! {
        result = &mut running => return result,
        error = reply(execution, answers, asked) => error,
    };
    // Nobody Can Answer Any More: End the Run Before Saying Why.
    let _ = execution.stop().await;
    let _ = running.await;
    Err(unanswered)
}

/// Replies Until the Caller Drops This; It Returns Only the Error That Leaves a Prompt Without an Answer.
async fn reply(execution: &Execution, answers: &Answers, asked: &mut HashSet<String>) -> Error {
    let client = &execution.client;
    let mut reconnect = Reconnect::new("prompts.watch", client.reconnect_timeout);
    let mut answered = HashSet::new();
    loop {
        let options = PromptsWatchOptions {
            execution_id: Some(execution.identifier().into()),
            context: client.context.clone(),
            ..Default::default()
        };
        let status = match client.resources.prompts.watch_with("", true, options).await {
            Err(status) => status,
            Ok(mut watch) => loop {
                let frame = match watch.next().await {
                    Ok(Some(frame)) => frame,
                    Ok(None) => return invalid("Answer Prompts", "Run Again; the Host Ended the Watch of Its Prompts"),
                    Err(status) => break status,
                };
                reconnect.received();
                for view in frame.prompts {
                    let Some(prompt) = view.prompt.filter(|prompt| view.response.is_none() && !answered.contains(&prompt.prompt_id)) else {
                        continue;
                    };
                    let sent = match choose(answers, &prompt.definition.unwrap_or_default(), asked) {
                        Ok(answer) => send(client, &prompt.prompt_id, answer).await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = sent {
                        return error;
                    }
                    answered.insert(prompt.prompt_id);
                }
            },
        };
        if let Err(error) = reconnect.reopen(status).await {
            return error;
        }
    }
}

fn choose(answers: &Answers, prompt: &PromptDefinition, asked: &mut HashSet<String>) -> Result<PromptAnswer> {
    let named = match answers {
        Answers::From(answer) => return Ok(answer(prompt)),
        Answers::Named(named) => named,
    };
    let label = prompt.metadata.as_ref().map_or("", |metadata| metadata.label.as_str());
    for name in [prompt.message.as_str(), label] {
        if let Some(answer) = named.get(name) {
            asked.insert(name.into());
            return Ok(answer.clone());
        }
    }
    let name = if prompt.message.is_empty() { label } else { &prompt.message };
    Err(invalid(&format!("Answer Prompt {name}"), "The Run Asked This Without a Prepared Answer; Add It to answers Under That Name"))
}

async fn send(client: &Client, prompt: &str, answer: PromptAnswer) -> Result<()> {
    let (choice, values, accepted) = match answer {
        PromptAnswer::Choice(choice) => (choice, HashMap::new(), true),
        PromptAnswer::Fields(values) => (String::new(), values, true),
        PromptAnswer::Cancel => (String::new(), HashMap::new(), false),
    };
    let options = PromptsAnswersCreateOptions {
        request_id: Some(mutations::request_id(None)?),
        context: client.context.clone(),
    };
    client
        .resources
        .prompts
        .answers
        .create_with(prompt, choice, MapValue { values: values.into_iter().collect() }, accepted, options)
        .await?;
    Ok(())
}

/* === Tests === */

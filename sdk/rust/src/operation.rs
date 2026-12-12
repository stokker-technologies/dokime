/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Operation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{future::Future, pin::Pin, sync::Arc};

// Third Party Imports
use ::harmos::OperationPolicy;
use ::harmos::Visibility;
use ::harmos::plugin;

// Local Imports
use crate::operations;
use crate::templates::Context;
use crate::{Error, Lane, Message, Payload, Result, context, context::Executions, stream::Registration};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

pub(crate) type FutureResult<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;
pub(crate) type Action<T> = Handler<T>;

/* === Structs === */

// An Ordinary Plugin Operation Composed by Value.
/// A plugin operation; compose it with `..Operation::new(identifier, visibility, handler)`.
pub struct Operation {
    pub handler: Wired,
    pub description: String,
    pub lane: Option<Lane>,
    pub replay_safe: bool,
    pub policy: Option<OperationPolicy>,
}

/// An operation's typed handler, bound to the plugin's executions when it registers.
pub struct Wired(Box<dyn FnOnce(Executions) -> plugin::Operation + Send>);

struct Function<H>(H);

/// A template lifecycle, step or criterion handler.
pub struct Handler<T>(Arc<dyn Execute<T>>);

/* === Enums === */

/* === Traits === */

trait Execute<T>: Send + Sync {
    fn execute<'a>(&'a self, context: &'a Context) -> FutureResult<'a, T>;
}

/* === Implementations === */

impl Operation {
    pub fn new<Q, R, H>(identifier: impl Into<String>, visibility: Visibility, handler: H) -> Self
    where
        Q: Payload,
        R: Payload,
        H: for<'a> AsyncFn(&'a operations::Context, Q) -> Result<R> + Send + Sync + 'static,
    {
        let identifier = identifier.into();
        Self {
            handler: Wired(Box::new(move |executions| {
                wire(identifier, visibility, async move |transport: &plugin::Context, request: Q::Message| {
                    let context = operations::Context::invocation(transport, &executions)?;
                    let response = handler(&context, Q::from_message(request)).await?;
                    Ok(response.into_message())
                })
            })),
            description: String::new(),
            lane: None,
            replay_safe: false,
            policy: None,
        }
    }
    pub(crate) fn registration(self) -> Result<Registration> {
        if let Some(policy) = &self.policy {
            validate_policy(policy)?;
        }
        Ok(Box::new(move |plugin, executions, _| {
            let mut operation = (self.handler.0)(executions);
            if !self.description.is_empty() {
                operation = operation.description(self.description);
            }
            if let Some(lane) = &self.lane {
                operation = operation.lane(lane);
            }
            if self.replay_safe {
                operation = operation.replay_safe();
            }
            if let Some(policy) = self.policy {
                operation = operation.policy(policy);
            }
            plugin.register(|registrar| registrar.register(operation))
        }))
    }
}

impl<T, H> Execute<T> for Function<H>
where
    H: for<'a> AsyncFn(&'a Context) -> Result<T> + Send + Sync + 'static,
{
    fn execute<'a>(&'a self, context: &'a Context) -> FutureResult<'a, T> {
        Box::pin(context::scope(context, (self.0)(context)))
    }
}

impl<T: 'static> Handler<T> {
    pub fn new<H>(handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<T> + Send + Sync + 'static,
    {
        Self(Arc::new(Function(handler)))
    }
    pub(crate) fn execute<'a>(&'a self, context: &'a Context) -> FutureResult<'a, T> {
        self.0.execute(context)
    }
}

impl<T> Clone for Handler<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/* === Public Functions === */

pub(crate) fn action<T: 'static, H>(handler: H) -> Action<T>
where
    H: for<'a> AsyncFn(&'a Context) -> Result<T> + Send + Sync + 'static,
{
    Handler::new(handler)
}

pub(crate) fn wire<Q, R, H>(identifier: impl Into<String>, visibility: Visibility, handler: H) -> plugin::Operation
where
    Q: Message,
    R: Message,
    H: for<'a> AsyncFn(&'a plugin::Context, Q) -> Result<R> + Send + Sync + 'static,
{
    plugin::Operation::new(identifier, async move |context: &plugin::Context, request| handler(context, request).await)
        .visibility(visibility)
}

pub(crate) fn validate_policy(policy: &OperationPolicy) -> Result<()> {
    let Some(retries) = policy.retries.as_ref() else {
        return Ok(());
    };
    let positive = |duration: &prost_types::Duration| {
        duration.seconds >= 0 && (0..1_000_000_000).contains(&duration.nanos) && (duration.seconds > 0 || duration.nanos > 0)
    };
    if retries.total_attempts == 0
        || !retries.initial.as_ref().is_some_and(positive)
        || retries.maximum.as_ref().is_some_and(|maximum| !positive(maximum))
    {
        return Err(Error::Invalid(
            "Declare Retry Policy: Supply Positive Attempts and a Positive Initial Backoff, With a Positive Maximum When Present".into(),
        ));
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::validate_policy;
    use crate::{OperationPolicy, RetryPolicy};
    use prost_types::Duration;

    #[test]
    fn retries_require_positive_backoff_before_host_admission() {
        assert!(validate_policy(&OperationPolicy::default()).is_ok());
        for initial in [None, Some(Duration::default()), Some(Duration { seconds: -1, nanos: 0 }), Some(Duration { seconds: 0, nanos: -1 })]
        {
            let policy = OperationPolicy {
                retries: Some(RetryPolicy {
                    total_attempts: 2,
                    initial,
                    ..Default::default()
                }),
                ..Default::default()
            };
            assert!(validate_policy(&policy).is_err());
        }
        let mut policy = OperationPolicy {
            retries: Some(RetryPolicy {
                total_attempts: 2,
                initial: Some(Duration { seconds: 0, nanos: 1 }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(validate_policy(&policy).is_ok());
        policy.retries.as_mut().unwrap().maximum = Some(Duration::default());
        assert!(validate_policy(&policy).is_err());
    }
}

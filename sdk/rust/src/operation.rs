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
use std::{any::TypeId, future::Future, pin::Pin, sync::Arc};

// Third Party Imports
use ::harmos::sdk::Visibility;
use ::harmos::sdk::plugin;

// Local Imports
use crate::operations;
use crate::templates::Context;
use crate::{Lane, Message, OperationPolicy, Payload, Result, authoring, context, context::Executions, stream::Registration};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

pub(crate) type FutureResult<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;
pub(crate) type Action<T> = Handler<T>;

/* === Structs === */

// An Ordinary Plugin Operation Composed by Value.
/// A plugin operation; compose it with `..Operation::new(identifier, visibility, handler)`.
/// It is served under the plugin's identifier, which `identifier` may leave out.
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

struct Bound<H, A> {
    handler: H,
    arguments: A,
}

/// A template lifecycle, step or criterion handler.
pub struct Handler<T> {
    run: Arc<dyn Execute<T>>,
    pub(crate) function: Option<TypeId>,
}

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
    pub(crate) fn registration(self, plugin: &str) -> Result<Registration> {
        let plugin = plugin.to_owned();
        Ok(Box::new(move |registrar, executions, _| {
            let operation = (self.handler.0)(executions);
            registrar.register(plugin::Operation {
                id: authoring::plugin_member(&plugin, &operation.id),
                description: self.description,
                lane: self.lane,
                policy: self.policy.map(Into::into),
                replay_safe: self.replay_safe,
                ..operation
            })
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

impl<T, H, A> Execute<T> for Bound<H, A>
where
    H: for<'a> AsyncFn(&'a Context, A) -> Result<T> + Send + Sync + 'static,
    A: Clone + Send + Sync + 'static,
{
    fn execute<'a>(&'a self, context: &'a Context) -> FutureResult<'a, T> {
        Box::pin(context::scope(context, (self.handler)(context, self.arguments.clone())))
    }
}

impl<T: 'static> Handler<T> {
    pub fn new<H>(handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<T> + Send + Sync + 'static,
    {
        Self {
            run: Arc::new(Function(handler)),
            function: authoring::function::<H>(),
        }
    }
    pub(crate) fn with_arguments<H, A>(handler: H, arguments: A) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, A) -> Result<T> + Send + Sync + 'static,
        A: Clone + Send + Sync + 'static,
    {
        Self {
            run: Arc::new(Bound { handler, arguments }),
            function: authoring::function::<H>(),
        }
    }
    pub(crate) fn execute<'a>(&'a self, context: &'a Context) -> FutureResult<'a, T> {
        self.run.execute(context)
    }
}

impl<T> Clone for Handler<T> {
    fn clone(&self) -> Self {
        Self {
            run: Arc::clone(&self.run),
            function: self.function,
        }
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
    plugin::Operation::new(identifier, visibility, async move |context: &plugin::Context, request| handler(context, request).await)
}

/* === Private Functions === */

/* === Tests === */

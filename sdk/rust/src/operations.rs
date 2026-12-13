/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Operation Authoring Context

/* === Modules === */

/* === Re-Exports === */

pub use crate::context::OperationCall;
pub use crate::operation::{Operation, Wired};
pub use crate::resource::Resource;
pub use ::harmos::plugin::StateHandle;

/* === Imports === */

// Standard Library Imports
use std::{collections::HashSet, sync::Arc, time::Duration};

// Third Party Imports
use ::harmos::{OperationInput, plugin};
use prost_types::Timestamp;

// Local Imports
use crate::context::{self, Executions};
use crate::plugin::HostRoot;
use crate::templates::Environment;
use crate::{Message, OperationPolicy, Payload, Record, Result, RetryPolicy};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

// An Operation Cannot Manufacture an Execution Context.
pub struct Context {
    inner: context::Context,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Context {
    /// Bind a Library Collection Invocation to the Same Author State as the Plugin.
    pub fn from_collection<T: Send + Sync + 'static>(transport: &plugin::Context, state: T) -> Result<Self> {
        let executions = Executions::new(Arc::new(state), HashSet::new());
        Self::invocation(transport, &executions)
    }

    pub(crate) fn from_inner(inner: context::Context) -> Self {
        Self { inner }
    }
    pub(crate) fn invocation(transport: &plugin::Context, executions: &Executions) -> Result<Self> {
        Ok(Self {
            inner: context::Context::invocation(transport, executions)?,
        })
    }
    pub(crate) fn host(&self) -> HostRoot {
        self.inner.host()
    }
    pub fn plugin<T: Send + Sync + 'static>(&self) -> Result<&T> {
        self.inner.plugin::<T>()
    }
    pub fn state(&self) -> Result<StateHandle> {
        self.inner.state()
    }
    /// The Calling Execution, Empty Outside an Execution Scope Such as a Viewer's Unscoped Samples.
    pub fn execution_id(&self) -> &str {
        self.inner.execution_id()
    }
    /// Read a Value the Calling Execution's Template Stored With `set`.
    pub fn get<T: Send + Sync + 'static>(&self) -> Result<Arc<T>> {
        self.inner.get::<T>()
    }
    pub fn attempt(&self) -> u32 {
        self.inner.attempt()
    }
    pub fn stop_requested(&self) -> bool {
        self.inner.stop_requested()
    }
    /// Invoke an Operation; Await It Directly or Set a Per-Call `.policy(...)`, Such as [`no_retry`], First.
    pub fn operation<Q: OperationInput>(&self, request: Q) -> OperationCall<'_, Q> {
        self.inner.operation(request)
    }
    pub async fn sleep(&self, duration: Duration) -> Result<()> {
        self.inner.sleep(duration).await
    }
    pub async fn now(&self) -> Result<Timestamp> {
        self.inner.now().await
    }
    pub async fn cancelled(&self) -> String {
        self.inner.cancelled().await
    }
    pub async fn secret(&self, identifier: &str) -> Result<Vec<u8>> {
        self.inner.secret(identifier).await
    }
    pub async fn save_secret(&self, identifier: &str, value: &str) -> Result<()> {
        self.inner.save_secret(identifier, value).await
    }
    pub async fn delete_secret(&self, identifier: &str) -> Result<()> {
        self.inner.delete_secret(identifier).await
    }
    pub async fn record<T: Payload>(&self, record: &Record<T>, value: T) -> Result<u64> {
        self.inner.record(record, value).await
    }
    pub async fn resource<T: Resource>(&self) -> Result<Arc<T>> {
        self.inner.resources.get::<T>(self).await
    }
    pub async fn settings<T: Message>(&self) -> Result<T> {
        self.inner.settings::<T>().await
    }
    pub async fn setting(&self, identifier: &str) -> Result<crate::SettingValue> {
        self.inner.setting(identifier).await
    }
    pub async fn duration_setting(&self, identifier: &str) -> Result<Duration> {
        self.inner.duration_setting(identifier).await
    }
    pub async fn environment(&self) -> Result<Environment> {
        self.inner.environment().await
    }
}

/* === Public Functions === */

/// One Attempt and No Backoff; the Callee's Declared Timeouts Still Apply.
pub fn no_retry() -> OperationPolicy {
    OperationPolicy {
        retries: Some(RetryPolicy { total_attempts: 1, ..Default::default() }),
        ..Default::default()
    }
}

/* === Private Functions === */

/* === Tests === */

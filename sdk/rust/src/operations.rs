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
pub use ::harmos::sdk::plugin::StateHandle;

/* === Imports === */

// Standard Library Imports
use std::{sync::Arc, time::Duration};

// Third Party Imports
use ::harmos::sdk::{OperationInput, plugin};
use harmos_protocol::model::{self, SettingValue, setting_value};
use prost_types::Timestamp;

// Local Imports
use crate::context::{self, Executions};
use crate::plugin::HostRoot;
use crate::templates::Environment;
use crate::{Metadata, Named, Record, Result, SecretDeclaration};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// How the host bounds and retries an operation; unset fields keep the callee's declared values on a call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OperationPolicy {
    /// Bound on the whole invocation, retries included.
    pub timeout: Option<Duration>,
    /// Bound on one attempt.
    pub attempt_timeout: Option<Duration>,
    /// Grace after a cancel before the host abandons the attempt.
    pub cancellation_timeout: Option<Duration>,
    /// Absent means one attempt; retries take effect only on a replay-safe operation.
    pub retries: Option<RetryPolicy>,
}

/// Attempts and host-clock backoff between them; a `maximum` selects exponential backoff.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RetryPolicy {
    /// Includes the first attempt.
    pub total_attempts: u32,
    pub initial: Duration,
    pub maximum: Option<Duration>,
    pub deterministic_jitter: bool,
}

/// A plugin setting operators edit on the host; its kind carries the type, default, bounds and choices.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub identifier: String,
    pub label: String,
    pub description: String,
    pub kind: SettingKind,
    /// Refuse activation until an operator saves a value.
    pub required: bool,
}

/// A secret the plugin reads with `ctx.secret(&TOKEN)`, as in
/// `const TOKEN: Secret = Secret::new("Remote API Token", "api_token");`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Secret {
    pub label: &'static str,
    /// The name it has in the host's Secret Storage.
    pub identifier: &'static str,
    pub description: &'static str,
    /// Whether the plugin cannot work without it.
    pub required: bool,
    /// Stored when the host registers the plugin while Secret Storage lacks it.
    pub default: Option<&'static str>,
}

// An Operation Cannot Manufacture an Execution Context.
pub struct Context {
    inner: context::Context,
}

/* === Enums === */

/// The value type of a setting with its default; the host enforces the bounds and choices.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    Flag { default: bool },
    Integer { default: i64, minimum: Option<i64>, maximum: Option<i64>, choices: Vec<i64> },
    Number { default: f64, minimum: Option<f64>, maximum: Option<f64>, choices: Vec<f64> },
    Text { default: String, choices: Vec<String> },
    Duration { default: Duration, minimum: Option<Duration>, maximum: Option<Duration>, choices: Vec<Duration> },
}

/* === Traits === */

/// A value type a setting can hold, read with `ctx.setting::<T>(name)`.
pub trait SettingType: Sized {
    #[doc(hidden)]
    fn from_setting(value: setting_value::Value) -> Option<Self>;
}

/* === Implementations === */

impl Secret {
    pub const fn new(label: &'static str, identifier: &'static str) -> Self {
        Self {
            label,
            identifier,
            description: "",
            required: true,
            default: None,
        }
    }
}

impl From<Secret> for SecretDeclaration {
    fn from(secret: Secret) -> Self {
        Self {
            metadata: Some(Metadata {
                identifier: secret.identifier.into(),
                label: secret.label.into(),
                description: secret.description.into(),
                ..Default::default()
            }),
            required: secret.required,
            default: secret.default.map(Into::into),
        }
    }
}

impl From<Setting> for model::SettingDeclaration {
    fn from(setting: Setting) -> Self {
        fn values<T>(items: Vec<T>, wrap: impl Fn(T) -> setting_value::Value) -> Vec<SettingValue> {
            items.into_iter().map(|item| SettingValue { value: Some(wrap(item)) }).collect()
        }
        fn bound<T>(item: Option<T>, wrap: impl Fn(T) -> setting_value::Value) -> Option<SettingValue> {
            item.map(|item| SettingValue { value: Some(wrap(item)) })
        }
        let wire = |item: Duration| setting_value::Value::Duration(duration(item));
        let (default, minimum, maximum, choices) = match setting.kind {
            SettingKind::Flag { default } => (setting_value::Value::Flag(default), None, None, Vec::new()),
            SettingKind::Integer { default, minimum, maximum, choices } => (
                setting_value::Value::Integer(default),
                bound(minimum, setting_value::Value::Integer),
                bound(maximum, setting_value::Value::Integer),
                values(choices, setting_value::Value::Integer),
            ),
            SettingKind::Number { default, minimum, maximum, choices } => (
                setting_value::Value::Number(default),
                bound(minimum, setting_value::Value::Number),
                bound(maximum, setting_value::Value::Number),
                values(choices, setting_value::Value::Number),
            ),
            SettingKind::Text { default, choices } => {
                (setting_value::Value::Text(default), None, None, values(choices, setting_value::Value::Text))
            }
            SettingKind::Duration { default, minimum, maximum, choices } => {
                (wire(default), bound(minimum, wire), bound(maximum, wire), values(choices, wire))
            }
        };
        Self {
            name: setting.identifier,
            title: setting.label,
            description: setting.description,
            default: Some(SettingValue { value: Some(default) }),
            minimum,
            maximum,
            choices,
            required: setting.required,
        }
    }
}

impl SettingType for bool {
    fn from_setting(value: setting_value::Value) -> Option<Self> {
        if let setting_value::Value::Flag(value) = value { Some(value) } else { None }
    }
}

impl SettingType for i64 {
    fn from_setting(value: setting_value::Value) -> Option<Self> {
        if let setting_value::Value::Integer(value) = value { Some(value) } else { None }
    }
}

impl SettingType for f64 {
    fn from_setting(value: setting_value::Value) -> Option<Self> {
        if let setting_value::Value::Number(value) = value { Some(value) } else { None }
    }
}

impl SettingType for String {
    fn from_setting(value: setting_value::Value) -> Option<Self> {
        if let setting_value::Value::Text(value) = value { Some(value) } else { None }
    }
}

impl SettingType for Duration {
    fn from_setting(value: setting_value::Value) -> Option<Self> {
        if let setting_value::Value::Duration(value) = value { Duration::try_from(value).ok() } else { None }
    }
}

impl OperationPolicy {
    /// One Attempt and No Backoff; the Callee's Declared Timeouts Still Apply.
    pub fn no_retry() -> Self {
        Self {
            retries: Some(RetryPolicy { total_attempts: 1, ..Default::default() }),
            ..Default::default()
        }
    }
}

impl From<OperationPolicy> for model::OperationPolicy {
    fn from(policy: OperationPolicy) -> Self {
        Self {
            timeout: policy.timeout.map(duration),
            attempt_timeout: policy.attempt_timeout.map(duration),
            cancellation_timeout: policy.cancellation_timeout.map(duration),
            retries: policy.retries.map(|retries| model::RetryPolicy {
                total_attempts: u64::from(retries.total_attempts),
                initial: (retries.total_attempts > 1).then(|| duration(retries.initial)),
                maximum: retries.maximum.map(duration),
                deterministic_jitter: retries.deterministic_jitter,
            }),
        }
    }
}

impl Context {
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
    /// Invoke an Operation; Await It Directly or Set a Per-Call `.policy(...)`, Such as [`OperationPolicy::no_retry`], First.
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
    pub async fn secret(&self, secret: &Secret) -> Result<Vec<u8>> {
        self.inner.secret(secret).await
    }
    pub async fn save_secret(&self, secret: &Secret, value: &str) -> Result<()> {
        self.inner.save_secret(secret, value).await
    }
    pub async fn delete_secret(&self, secret: &Secret) -> Result<()> {
        self.inner.delete_secret(secret).await
    }
    /// Write one record, as in `ctx.record(Trip { reason: reading.fault })`.
    pub async fn record<T: Record>(&self, value: T) -> Result<u64> {
        self.inner.record(value).await
    }
    /// Write one record of a type declared with `named`.
    pub async fn record_as<T: Record>(&self, record: &Named<T>, value: T) -> Result<u64> {
        self.inner.record_as(record, value).await
    }
    pub async fn resource<T: Resource>(&self) -> Result<Arc<T>> {
        self.inner.resources.get::<T>(self).await
    }
    /// Read One Setting as the Type Its Declaration Gives.
    pub async fn setting<T: SettingType>(&self, name: &str) -> Result<T> {
        self.inner.setting::<T>(name).await
    }
    pub async fn environment(&self) -> Result<Environment> {
        self.inner.environment().await
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn duration(value: Duration) -> prost_types::Duration {
    prost_types::Duration::try_from(value).unwrap_or(prost_types::Duration { seconds: i64::MAX, nanos: 999_999_999 })
}

/* === Tests === */

/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Product Plugin Administration and Native Payload Mapping

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::{Path, PathBuf};
use std::sync::Arc;

// Third Party Imports
use harmos_operations::host::declarations::{plugins, settings};
use harmos_protocol::host;
use harmos_protocol::model::{Classification, Failure, FileReference};
use harmos_runtime::operations::{
    ExecutionContext, Grpc, HostContext, NativeOperation, OperationPolicy, ProtobufOperation, ProtobufOutput, Resource, ServingError,
    Visibility,
};
use prost_reflect::ServiceDescriptor;
use semver::{Version, VersionReq};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

// Local Imports
use crate::host::files::transfer::NativeReader;
use crate::host::{Context, PluginEdit};
use crate::native::Binding;
use dokime_protocol::host::PluginsCreateRequest;

/* === Constants === */

/// An Install Returns Once the Plugin Is Ready, and a First Start May Build the Plugin's Environment.
const INSTALL: OperationPolicy = OperationPolicy {
    timeout: std::time::Duration::from_secs(360),
    attempt_timeout: std::time::Duration::from_secs(360),
    ..<plugins::Create as NativeOperation>::POLICY
};

/* === Macros === */

macro_rules! unary {
    ($name:ident, $native:path, $request:path, $response:path, $package:literal, $service:literal, $method:literal) => {
        pub struct $name;
        impl ProtobufOperation for $name {
            type Request = $request;
            type Response = $response;
            type Endpoints = ();
            const ID: &'static str = concat!($package, ".", $service, "/", $method);
            const GRPC: Option<Grpc> = Some(Grpc::new($package, $service, $method));
            const POLICY: OperationPolicy = <$native as NativeOperation>::POLICY;
            const VISIBILITY: Visibility = Visibility::Public;
            const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>()];
            fn service() -> Option<ServiceDescriptor> {
                dokime_protocol::descriptor_pool().get_service_by_name(concat!($package, ".", $service))
            }
            async fn run(execution: ExecutionContext, request: Self::Request, _: &()) -> Result<Self::Response, ServingError> {
                let host = execution.resource::<HostContext>().map_err(|_| ServingError::Catalog)?;
                host.for_call().call::<$native>(request).await.map_err(|source| ServingError::Native(Arc::new(source)))
            }
        }
    };
}

/// A Plugins Operation Whose Applied Result the Host Root Keeps.
macro_rules! recorded {
    ($name:ident, $native:ty, $request:ty, $response:ty, $package:literal, $service:literal, $method:literal, |$context:ident, $req:ident, $res:ident| $edit:expr) => {
        pub struct $name;
        impl ProtobufOperation for $name {
            type Request = $request;
            type Response = $response;
            type Endpoints = ();
            const ID: &'static str = concat!($package, ".", $service, "/", $method);
            const GRPC: Option<Grpc> = Some(Grpc::new($package, $service, $method));
            const POLICY: OperationPolicy = <$native as NativeOperation>::POLICY;
            const VISIBILITY: Visibility = Visibility::Public;
            const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>(), Resource::of::<Binding>()];
            fn service() -> Option<ServiceDescriptor> {
                dokime_protocol::descriptor_pool().get_service_by_name(concat!($package, ".", $service))
            }
            async fn run(execution: ExecutionContext, request: Self::Request, _: &()) -> Result<Self::Response, ServingError> {
                let host = execution.resource::<HostContext>().map_err(|_| ServingError::Catalog)?;
                let $context = bound(&execution)?;
                let _edit = $context.plugin_folder.clone().lock_owned().await;
                let $req = request.clone();
                let $res = host.for_call().call::<$native>(request).await.map_err(|source| ServingError::Native(Arc::new(source)))?;
                let edit: Option<PluginEdit> = $edit;
                if let Some(edit) = edit {
                    $context.host.record_plugin(edit).await.map_err(crate::native::failure)?;
                }
                Ok($res)
            }
        }
    };
}

/* === Type Aliases === */

/* === Structs === */

pub struct Create;

pub struct Watch;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

unary!(Get, plugins::Get, host::PluginsGetRequest, host::PluginsGetResponse, "dokime.host.v1", "Plugins", "Get");

unary!(List, plugins::List, host::PluginsListRequest, host::PluginsListResponse, "dokime.host.v1", "Plugins", "List");

impl ProtobufOperation for Create {
    type Request = PluginsCreateRequest;
    type Response = host::PluginsCreateResponse;
    type Endpoints = ();
    const ID: &'static str = "dokime.host.v1.Plugins/Create";
    const GRPC: Option<Grpc> = Some(Grpc::new("dokime.host.v1", "Plugins", "Create"));
    const POLICY: OperationPolicy = INSTALL;
    const VISIBILITY: Visibility = Visibility::Public;
    const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>(), Resource::of::<Binding>()];
    fn service() -> Option<ServiceDescriptor> {
        dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Plugins")
    }
    async fn run(execution: ExecutionContext, request: Self::Request, _: &()) -> Result<Self::Response, ServingError> {
        let host = execution.resource::<HostContext>().map_err(|_| ServingError::Catalog)?;
        let context = bound(&execution)?;
        context.host.require_plugin_install().map_err(crate::native::failure)?;
        let _edit = context.plugin_folder.clone().lock_owned().await;
        if let Some(bundle) = request.bundle {
            let enabled = request.value.is_none_or(|value| value.enabled);
            let entry = install(&context, &request.name, request.placement.as_ref(), bundle, enabled).await?;
            return Ok(host::PluginsCreateResponse { entry: Some(entry) });
        }
        // A Plugin That Registers Itself Ends With Its Process, So Only an Address Registered From Outside Is Kept.
        let registered = request.sdk_version.is_some();
        let created = register(host.for_call(), request).await?;
        if let Some(entry) = &created.entry
            && let Some(host::plugin_placement::Kind::Remote(remote)) =
                entry.placement.as_ref().and_then(|placement| placement.kind.as_ref())
        {
            let edit = PluginEdit::Remote {
                name: entry.name.clone(),
                address: (!registered).then(|| remote.url.clone()),
                enabled: entry.value.as_ref().is_some_and(|value| value.enabled),
            };
            context.host.record_plugin(edit).await.map_err(crate::native::failure)?;
        }
        Ok(created)
    }
}

/// Register or Reuse an Entry; a Restarted Registered Plugin Keeps the Entry It Registered.
async fn register(call: harmos_runtime::Call, request: PluginsCreateRequest) -> Result<host::PluginsCreateResponse, ServingError> {
    {
        let call = call;
        let native = |source| ServingError::Native(Arc::new(source));
        let url = match request.placement.as_ref().and_then(|placement| placement.kind.as_ref()) {
            Some(host::plugin_placement::Kind::Remote(remote)) => remote.url.clone(),
            _ => return call.call::<plugins::Create>(library(request)).await.map_err(native),
        };
        if let Some(sdk_version) = &request.sdk_version {
            compatible(&request.name, sdk_version, env!("CARGO_PKG_VERSION"))?;
        }

        // A Restarted Registered Plugin Reuses Its Entry, Matched by the Plugin Identifier It Registers Under.
        let listed = call.call::<plugins::List>(host::PluginsListRequest { at: None }).await.map_err(native)?;
        let Some(existing) = listed.entries.into_iter().find(|entry| entry.name == request.name) else {
            return call.call::<plugins::Create>(library(request)).await.map_err(native);
        };
        let registered = match existing.placement.as_ref().and_then(|placement| placement.kind.as_ref()) {
            Some(host::plugin_placement::Kind::Remote(registered)) => registered.url.clone(),
            _ => return call.call::<plugins::Create>(library(request)).await.map_err(native),
        };
        let value = request.value.unwrap_or_default();
        let create = library(request);
        if registered != url {
            // The Library Keeps a Remote Placement Fixed, So a New Address Replaces the Entry Under the Same Name.
            call.call::<plugins::Delete>(host::PluginsDeleteRequest {
                name: existing.name,
                expected_revision: existing.revision,
            })
            .await
            .map_err(native)?;
            return call.call::<plugins::Create>(create).await.map_err(native);
        }
        if existing.value.as_ref().is_none_or(|current| current.enabled != value.enabled) {
            let set = call
                .call::<plugins::Set>(host::PluginsSetRequest {
                    name: existing.name,
                    value: Some(value),
                    expected_revision: existing.revision,
                })
                .await
                .map_err(native)?;
            return Ok(host::PluginsCreateResponse { entry: set.entry });
        }
        if !value.enabled
            || matches!(host::PluginState::try_from(existing.state), Ok(host::PluginState::Ready | host::PluginState::Connecting))
        {
            return Ok(host::PluginsCreateResponse { entry: Some(existing) });
        }
        let restarted = call
            .call::<plugins::Restart>(host::PluginsRestartRequest {
                name: existing.name,
                expected_revision: existing.revision,
            })
            .await
            .map_err(native)?;
        Ok(host::PluginsCreateResponse { entry: restarted.entry })
    }
}

recorded!(
    Set,
    plugins::Set,
    host::PluginsSetRequest,
    host::PluginsSetResponse,
    "dokime.host.v1",
    "Plugins",
    "Set",
    |context, request, response| {
        request.value.map(|value| PluginEdit::Enabled {
            name: request.name,
            enabled: value.enabled,
        })
    }
);

/// Remove a Plugin: Its Bundle Leaves the Plugins Folder First, So a Failed Removal Never Brings It Back.
pub struct Delete;

impl ProtobufOperation for Delete {
    type Request = host::PluginsDeleteRequest;
    type Response = host::PluginsDeleteResponse;
    type Endpoints = ();
    const ID: &'static str = "dokime.host.v1.Plugins/Delete";
    const GRPC: Option<Grpc> = Some(Grpc::new("dokime.host.v1", "Plugins", "Delete"));
    const POLICY: OperationPolicy = <plugins::Delete as NativeOperation>::POLICY;
    const VISIBILITY: Visibility = Visibility::Public;
    const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>(), Resource::of::<Binding>()];
    fn service() -> Option<ServiceDescriptor> {
        dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Plugins")
    }
    async fn run(execution: ExecutionContext, request: Self::Request, _: &()) -> Result<Self::Response, ServingError> {
        let host = execution.resource::<HostContext>().map_err(|_| ServingError::Catalog)?;
        let context = bound(&execution)?;
        context.host.require_plugin_install().map_err(crate::native::failure)?;
        let _edit = context.plugin_folder.clone().lock_owned().await;
        let edit = PluginEdit::Removed { name: request.name.clone() };
        context.host.record_plugin(edit).await.map_err(crate::native::failure)?;
        host.for_call().call::<plugins::Delete>(request).await.map_err(|source| ServingError::Native(Arc::new(source)))
    }
}

unary!(Restart, plugins::Restart, host::PluginsRestartRequest, host::PluginsRestartResponse, "dokime.host.v1", "Plugins", "Restart");

unary!(
    SettingsList,
    settings::List,
    host::plugins::SettingsListRequest,
    host::plugins::SettingsListResponse,
    "dokime.host.v1.plugins",
    "Settings",
    "List"
);

recorded!(
    SettingsSet,
    settings::Set,
    host::plugins::SettingsSetRequest,
    host::plugins::SettingsSetResponse,
    "dokime.host.v1.plugins",
    "Settings",
    "Set",
    |context, request, response| response.value.clone().map(|values| PluginEdit::Settings { name: request.name, values })
);

impl ProtobufOperation for Watch {
    type Request = host::PluginsWatchRequest;
    type Response = host::PluginsWatchResponse;
    type Endpoints = ProtobufOutput<Self::Response>;
    const ID: &'static str = "dokime.host.v1.Plugins/Watch";
    const GRPC: Option<Grpc> = Some(Grpc::new("dokime.host.v1", "Plugins", "Watch"));
    const POLICY: OperationPolicy = <plugins::Watch as NativeOperation>::POLICY;
    const VISIBILITY: Visibility = Visibility::Public;
    const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>(), Resource::of::<crate::native::Binding>()];
    fn service() -> Option<ServiceDescriptor> {
        dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Plugins")
    }
    async fn run(execution: ExecutionContext, request: Self::Request, output: &Self::Endpoints) -> Result<Self::Response, ServingError> {
        crate::wrappers::forward::<plugins::Watch, _>(execution, request, output, |response| response).await
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// The Host Context the Recorded Plugin Operations Keep Their Edits Through.
fn bound(execution: &ExecutionContext) -> Result<Arc<Context>, ServingError> {
    execution.resource::<Binding>().map_err(|_| ServingError::Catalog)?.context().ok_or(ServingError::Catalog)
}

/// Install or Upgrade an Uploaded Bundle Through the Plugins Folder.
///
/// The uploaded content is released once the folder holds its copy, so a bundle is kept only once.
async fn install(
    context: &Context, name: &str, placement: Option<&host::PluginPlacement>, content: FileReference, enabled: bool,
) -> Result<host::PluginEntry, ServingError> {
    if !matches!(placement.and_then(|placement| placement.kind.as_ref()), None | Some(host::plugin_placement::Kind::Managed(_))) {
        return Err(crate::native::failure(crate::Error::Invalid("Install Plugin: A Bundle Installs a Managed Placement Only".into())));
    }
    let folder = PathBuf::from(context.host.bootstrap_paths().plugins);
    let staged = folder.join(format!(".{}.partial", Uuid::now_v7()));
    let io = |error: std::io::Error| crate::Error::Unavailable(format!("Keep Plugin Bundle in {}: {error}", folder.display()));
    let copied = async {
        tokio::fs::create_dir_all(&folder).await.map_err(io)?;
        let mut reader = NativeReader::new(context, content.clone(), None)?;
        let mut file = tokio::fs::File::create(&staged).await.map_err(io)?;
        while let Some(chunk) = reader.next_chunk().await? {
            file.write_all(&chunk).await.map_err(io)?;
        }
        file.sync_all().await.map_err(io)?;
        crate::Result::Ok(())
    }
    .await;
    if let Err(error) = copied {
        discard(&staged).await;
        return Err(crate::native::failure(error));
    }
    if let Err(error) = crate::host::files::delete::release(context, content, &Uuid::now_v7().to_string()).await {
        tracing::warn!(%error, "Release Uploaded Plugin Bundle");
    }
    context.host.install_bundle(staged, name, enabled).await.map_err(crate::native::failure)
}

async fn discard(staged: &Path) {
    if let Err(error) = tokio::fs::remove_file(staged).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(%error, file = %staged.display(), "Remove Staged Plugin Bundle");
    }
}

/// The Library Create Request Without the Product's SDK Version.
fn library(request: PluginsCreateRequest) -> host::PluginsCreateRequest {
    host::PluginsCreateRequest {
        name: request.name,
        placement: request.placement,
        value: request.value,
        origin: request.origin,
    }
}

/// Refuse a Registered Plugin Built Against a Product SDK This Host Cannot Serve.
fn compatible(plugin: &str, sdk_version: &str, host_version: &str) -> Result<(), ServingError> {
    let refuse = |message: String, action: String| {
        ServingError::Handler(
            Failure {
                classification: Classification::Permanent as i32,
                code: "plugin_incompatible".into(),
                message,
                action,
                plugin: plugin.into(),
                ..Default::default()
            }
            .into(),
        )
    };
    let built = Version::parse(sdk_version).map_err(|_| {
        refuse(
            format!("Register Plugin {plugin}: Invalid SDK Version {sdk_version:?}"),
            format!("Report the Dokime SDK Version the Plugin Was Built Against; This Host Runs Dokime {host_version}"),
        )
    })?;
    let host = Version::parse(host_version).map_err(|_| ServingError::Catalog)?;
    let requirement = VersionReq::parse(&format!("^{built}")).map_err(|_| ServingError::Catalog)?;
    if !requirement.matches(&host) {
        return Err(refuse(
            format!("Register Plugin {plugin}: Built Against Dokime SDK {built}, but This Host Runs Dokime {host}"),
            format!("Rebuild the Plugin With Dokime SDK {host}, or Run a Host Compatible With SDK {built}"),
        ));
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use harmos_protocol::model::Failure;
    use harmos_runtime::operations::ServingError;

    use super::compatible;

    #[test]
    fn registration_compatibility_follows_the_sdk_caret_range() {
        assert!(compatible("fixture", "0.1.5", "0.1.5").is_ok());
        assert!(compatible("fixture", "0.1.3", "0.1.5").is_ok());
        for refused in ["0.1.6", "0.2.0", "1.0.0", "", "latest"] {
            let Err(ServingError::Handler(refusal)) = compatible("fixture", refused, "0.1.5") else {
                panic!("SDK {refused:?} Must Be Refused");
            };
            let failure = Failure::from(&refusal);
            assert_eq!(failure.code, "plugin_incompatible");
            assert_eq!(failure.plugin, "fixture");
        }
    }
}

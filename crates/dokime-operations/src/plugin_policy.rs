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
use std::sync::Arc;

// Third Party Imports
use harmos_operations::host::declarations::{plugins, settings};
use harmos_protocol::host;
use harmos_protocol::model::{Classification, Failure};
use harmos_runtime::operations::{
    ExecutionContext, Grpc, HostContext, NativeOperation, OperationPolicy, ProtobufOperation, ProtobufOutput, Resource, ServingError,
    Visibility,
};
use prost_reflect::ServiceDescriptor;
use semver::{Version, VersionReq};

// Local Imports
use dokime_protocol::host::PluginsCreateRequest;

/* === Constants === */

/// The Library's Failure Code for a Create Whose Entry Name Is Already Registered.
const EXISTS: &str = "entry_exists";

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
    const POLICY: OperationPolicy = <plugins::Create as NativeOperation>::POLICY;
    const VISIBILITY: Visibility = Visibility::Public;
    const RESOURCES: &'static [Resource] = &[Resource::of::<HostContext>()];
    fn service() -> Option<ServiceDescriptor> {
        dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Plugins")
    }
    async fn run(execution: ExecutionContext, request: Self::Request, _: &()) -> Result<Self::Response, ServingError> {
        let host = execution.resource::<HostContext>().map_err(|_| ServingError::Catalog)?;
        let call = host.for_call();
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
        // The Library Answers a Replayed Request Identifier With Its Original Response and Refuses a Conflicting One.
        let value = request.value.unwrap_or_default();
        let create = library(request);
        match call.call::<plugins::Create>(create.clone()).await {
            Ok(replayed) => return Ok(replayed),
            Err(error) if error.failure().map(Failure::from).is_some_and(|failure| failure.code == EXISTS) => {}
            Err(error) => return Err(native(error)),
        }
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
            return Ok(host::PluginsCreateResponse { entry: set.entry, receipt: set.receipt });
        }
        if !value.enabled
            || matches!(host::PluginState::try_from(existing.state), Ok(host::PluginState::Ready | host::PluginState::Connecting))
        {
            return Ok(host::PluginsCreateResponse { entry: Some(existing), receipt: None });
        }
        let restarted = call
            .call::<plugins::Restart>(host::PluginsRestartRequest {
                name: existing.name,
                expected_revision: existing.revision,
            })
            .await
            .map_err(native)?;
        Ok(host::PluginsCreateResponse { entry: restarted.entry, receipt: None })
    }
}

unary!(Set, plugins::Set, host::PluginsSetRequest, host::PluginsSetResponse, "dokime.host.v1", "Plugins", "Set");

unary!(Delete, plugins::Delete, host::PluginsDeleteRequest, host::PluginsDeleteResponse, "dokime.host.v1", "Plugins", "Delete");

unary!(Restart, plugins::Restart, host::PluginsRestartRequest, host::PluginsRestartResponse, "dokime.host.v1", "Plugins", "Restart");

unary!(Replace, plugins::Replace, host::PluginsReplaceRequest, host::PluginsReplaceResponse, "dokime.host.v1", "Plugins", "Replace");

unary!(
    SettingsList,
    settings::List,
    host::plugins::SettingsListRequest,
    host::plugins::SettingsListResponse,
    "dokime.host.v1.plugins",
    "Settings",
    "List"
);

unary!(
    SettingsSet,
    settings::Set,
    host::plugins::SettingsSetRequest,
    host::plugins::SettingsSetResponse,
    "dokime.host.v1.plugins",
    "Settings",
    "Set"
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

/// The Library Create Request Without the Product's SDK Version.
fn library(request: PluginsCreateRequest) -> host::PluginsCreateRequest {
    host::PluginsCreateRequest {
        request_id: request.request_id,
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

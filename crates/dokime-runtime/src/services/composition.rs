/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Library Service Composition

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::Path;
use std::{
    num::{NonZeroU32, NonZeroUsize},
    result,
    sync::Arc,
};

// Third Party Imports
use harmos_protocol::host::access::ListenerValue;
use harmos_protocol::model::{StorageTransferSettings, TransferFraming};
use harmos_runtime::Lifecycle;
use harmos_runtime::clock;
use harmos_runtime::config::ManagedStorageSettings;
use harmos_runtime::operations;
use harmos_runtime::operations::Lane;
use harmos_runtime::plugin::grpc::{IntervalLag, PlacementSettings};
use harmos_runtime::plugin::manager::{Manager, PluginManagerSettings, PluginStateSettings};
use harmos_runtime::state::Never;
use harmos_runtime::storage::Cursor;
use harmos_runtime::storage::{
    ReadLimits, StorageFilesystemSettings, StorageManager, StoragePolicy, StorageRequestSettings, StorageResponseSettings, StorageSettings,
};
use harmos_runtime::{
    Runtime, Setup, Startup,
    grpc::{self, access::AccessSettings},
};

// Local Imports
use super::ClientSettings;
use crate::streams::{Samples, Timing};
use crate::{Error, Host, Result, STOP_GRACE, plugin_settings};
use dokime_operations::host::settings::get;
use dokime_operations::native::Binding;
use dokime_storage::{Backend, BackendLease, persisted};

/* === Constants === */

/// Full-Size Messages the Host Prepares at Once at Least; Each Core Adds One, So Concurrent Replies Never Refuse
/// Each Other on a Busy Machine. A Reply Beyond the Budget Fails With "Operation Preparation Bytes Are Retained".
const PREPARED_MESSAGES: NonZeroUsize = NonZeroUsize::new(4).unwrap();

const PAIRING_LABEL_BYTES: NonZeroUsize = NonZeroUsize::new(256).unwrap();

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(crate) struct Application;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Lifecycle for Application {
    type Config = Option<ClientSettings>;
    type Error = Error;
    type Context = Startup<Self>;
    async fn prepare(settings: Option<ClientSettings>, setup: &mut Setup<Self>) -> result::Result<Self, Self::Error> {
        let settings = settings.ok_or_else(|| Error::Invalid("Compose Host: Supply Operation Settings".into()))?;
        let registration = dokime_operations::native::registration(&settings).map_err(|source| Error::Invalid(source.to_string()))?;
        setup.settings().with_registration(registration);
        Ok(Self)
    }
}
impl harmos_runtime::Application for Application {
    type State = ();
    type Transaction = Never;
    type Record = ();
}

/* === Public Functions === */

pub(super) async fn launch(
    host: &Host, root: &Path, settings: &ClientSettings, binding: Arc<Binding>,
) -> Result<(Arc<Runtime<Application>>, BackendLease, Manager)> {
    let source = host.settings.clock.clone();
    let store = &host.store;
    let placement = &host.settings.placement;
    let sample_scopes = host.executions.inner.sample_scopes.clone();
    let capturing_scopes = sample_scopes.clone();
    let sample_failures = host.executions.inner.sample_failures.clone();
    let backend_settings = store.storage_settings();
    let capacity =
        NonZeroUsize::new(settings.max_cases).ok_or_else(|| Error::Invalid("Start Storage: Supply Positive Admission Capacity".into()))?;
    let rows =
        NonZeroUsize::new(settings.page_items).ok_or_else(|| Error::Invalid("Start Storage: Supply Positive Page Capacity".into()))?;
    let bytes = NonZeroUsize::new(settings.message_bytes)
        .ok_or_else(|| Error::Invalid("Start Storage: Supply Positive Message Capacity".into()))?;
    let chunk_bytes = settings
        .message_bytes
        .min(placement.message_bytes.get())
        .checked_sub(TransferFraming::Bytes as usize)
        .and_then(NonZeroUsize::new)
        .ok_or_else(|| Error::Invalid("Start Storage Transfers: Allow Transfer Framing Within the Message Capacity".into()))?;
    // Storage Paces Its Flushes and Bounds Its Backend Calls on Wall Time, So a Held or Jumping Scheduler Clock Never
    // Strands a Queued Write or Expires a Call in Flight.
    let paced = clock::Clock::real_at(crate::clock::date(source.now_ns()));
    let catalog = persisted::catalog();
    let (backends, lease) = Backend::open_with_execution(store, catalog.clone(), paced.clone())?;
    let storage = StorageManager::with_catalog(
        catalog,
        backends,
        StorageSettings {
            transfer: StorageTransferSettings {
                chunk_bytes: Some(
                    u64::try_from(chunk_bytes.get()).map_err(|source| Error::Invalid(format!("Start Storage Transfers: {source}")))?,
                ),
            },
            // Dokime Settings Own How Often Harmos Persists Its Queued Writes.
            policy: StoragePolicy {
                flush_interval: backend_settings.write_flush_interval,
                flush_bytes: backend_settings.write_flush_bytes,
                ..StoragePolicy::default()
            },
            request: StorageRequestSettings {
                max_file_productions: capacity,
                max_mutation_receipts: capacity,
                max_pending_queries: capacity,
                max_active_queries: capacity,
                max_pending_write_batches: capacity,
                max_active_file_operations: capacity,
                max_pending_write_bytes: backend_settings.pending_bytes,
            },
            response: StorageResponseSettings { batch_rows: rows, batch_bytes: bytes },
            filesystem: StorageFilesystemSettings {
                poll_interval: backend_settings.flush_interval,
                max_entries: capacity,
                event_capacity: capacity,
            },
        },
    )
    .map_err(|source| Error::ComposedStartup(Box::new(source)))?;
    let plugins = Manager::new(
        storage.clone(),
        PluginManagerSettings {
            namespace: store.identity().to_owned(),
            state: PluginStateSettings { max_bytes: bytes },
            directory: root.canonicalize()?.join(crate::host::plugin_folder::FOLDER).join(crate::host::plugin_folder::UNPACKED),
            target: dokime_packaging::bundle::native_target().into(),
            placement: PlacementSettings {
                reconnect_delay: placement.reconnect_delay,
                stop_grace: STOP_GRACE,
                stream_window: placement.stream_window,
                interval_window: placement.interval_window,
                interval_lag: IntervalLag::new(placement.interval_lag, NonZeroU32::new(3).unwrap()),
            },
            bundle: Default::default(),
            entries: capacity,
            create_receipts: capacity,
            command_capacity: capacity,
            retained_cuts: capacity,
            watch_capacity: capacity,
            response_bytes: bytes,
        },
    )
    .map_err(|source| Error::ComposedStartup(Box::new(source)))?;
    let runtime = Box::pin(Runtime::<Application>::start_with((), Some(settings.clone()), |setup| {
        setup.resource::<Binding>(binding);
        setup.settings().operation_middleware(Arc::new(Timing));
        setup.settings().attach_streams(Samples {
            store: store.clone(),
            failures: sample_failures,
            cursor: Cursor::ORIGIN,
            scopes: sample_scopes,
        });
        let recovery = ManagedStorageSettings {
            replay: ReadLimits {
                rows,
                bytes: backend_settings.pending_bytes,
            },
            capture: ReadLimits {
                rows,
                bytes: backend_settings.pending_bytes,
            },
            journal_tail: capacity.get(),
            snapshots: None,
        };
        setup
            .settings()
            .clock(paced)
            .storage(&storage)
            .managed_storage(recovery)
            .plugins(plugins.clone())
            .grpc_plugin_settings(plugin_settings(placement));
        setup.settings().operation_settings(operations::Settings {
            // Responses Prepare Concurrently; One Full-Size Message Must Never Need the Whole Budget.
            preparation_bytes: Some(prepared_bytes(bytes)),
            ..Default::default()
        });
        setup.catalog(harmos_operations::host_catalog(), Lane::default());
        setup.catalog(harmos_operations::storage_catalog(), Lane::default());
        setup.catalog(harmos_operations::lifecycle_catalog(), Lane::default());
    }))
    .await
    .map_err(|error| Error::ComposedStartup(Box::new(error)))?;
    runtime.streams.capture_resolver(move |stream, _| {
        let scopes = capturing_scopes.lock().expect("sample scope lock is healthy");
        scopes.iter().filter(|(_, scope)| scope.captures(stream)).map(|(execution, _)| execution.clone()).collect()
    });
    // Facts and Samples Go Through the Started Storage Writer From Here On.
    store.attach(&storage).await.map_err(|source| Error::ComposedStartup(Box::new(source)))?;
    let runtime = Arc::new(runtime);
    plugins.start(&runtime).await.map_err(|source| Error::ComposedStartup(Box::new(source)))?;
    Ok((runtime, lease, plugins))
}

pub(super) fn transport(settings: &ClientSettings) -> grpc::Settings {
    let mut transport = grpc::Settings {
        request_timeout: settings.watch_timeout,
        shutdown_timeout: settings.mutation_timeout,
        ..Default::default()
    };
    transport.operations.opening_timeout = settings.read_timeout;
    transport.operations.decode.message_bytes = NonZeroUsize::new(settings.message_bytes).unwrap();
    transport.operations.encode.message_bytes = NonZeroUsize::new(settings.message_bytes).unwrap();
    transport
}

pub(super) fn access_settings(settings: &ClientSettings) -> AccessSettings {
    let snapshot = get::initial_preferences();
    let listener = snapshot.value.expect("declared application settings").listener.expect("declared listener settings");
    AccessSettings {
        listener: ListenerValue {
            enabled: listener.enabled,
            endpoint: listener.address,
            certificate_names: listener.certificate_names,
        },
        transport: transport(settings),
        handshake_timeout: settings.read_timeout,
        pairings: NonZeroUsize::new(settings.max_cases).unwrap(),

        label_bytes: PAIRING_LABEL_BYTES,
    }
}

/* === Private Functions === */

/// The Bytes Concurrent Replies May Prepare, Within the Library's 32-Bit Budget.
fn prepared_bytes(message: NonZeroUsize) -> NonZeroUsize {
    let messages = PREPARED_MESSAGES.max(std::thread::available_parallelism().unwrap_or(PREPARED_MESSAGES));
    message.saturating_mul(messages).min(NonZeroUsize::new(u32::MAX as usize).unwrap())
}

/* === Tests === */

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    result, slice,
    sync::{Arc, Mutex, MutexGuard, TryLockError},
};

// Third Party Imports
use harmos_protocol::model::Declarations;
use harmos_protocol::model::History;
use harmos_protocol::model::Position;
use harmos_protocol::model::Receipt;
use prost::Message;
use prost_reflect::DescriptorPool;
use prost_reflect::DynamicMessage;
use prost_types::Timestamp;
use rusqlite::Transaction;
use rusqlite::TransactionBehavior;
use rusqlite::{Connection, InterruptHandle, OpenFlags, OptionalExtension, params, params_from_iter, types::ValueRef};
use sha2::{Digest, Sha256};
use tokio::sync::watch::{self, Receiver, Sender};
use uuid::Uuid;

// Local Imports
use crate::telemetry::aggregates::SummaryReads;
use crate::{Error, Evidence, Execution, ExecutionSnapshot, ExecutionState, Result, Sample, StatisticsRead, storage_defaults};
use crate::{StorageSettings, expressions, frozen, stream_windows, telemetry};
use dokime_protocol::host::ExecutionOutcome;
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::model::RecordContracts;
use dokime_protocol::model::Termination;
use dokime_protocol::model::origin;

/* === Constants === */

/// One Database Holds Dokime's Tables and the Native Storage Backend's.
pub(crate) const DATABASE: &str = "storage.sqlite3";
/// Query Spill Files Live Beside the Data They Read; the Folder Is Emptied at Every Open.
const SPILL: &str = "spill";
pub(crate) const APPLICATION_ID: i32 = 0x444b4e58;
/// Raised on Every Layout Change; Older Roots Are Refused, Never Migrated.
pub(crate) const FORMAT_VERSION: i32 = 8;
/// The Evidence Store and the Native Backend Write the Same Database Through Their Own Connections. Each Waits for
/// the Other's Commit as It Would for a Shared Writer Lock (SQLite's Longest Busy Wait), Never Failing a Write as Busy.
/// Concurrent Host Reads; Each Holds One Read-Only Connection for One Query.
const READERS: usize = 4;
static READ_TURN: AtomicUsize = AtomicUsize::new(0);
pub(crate) const WRITER_WAIT: std::time::Duration = std::time::Duration::from_millis(i32::MAX as u64);
/// SQLite's Own Busy Backoff, in Milliseconds; Later Retries Repeat the Last Step.
const BUSY_BACKOFF_MS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];

/* === Macros === */

/* === Type Aliases === */

type StatisticsCache = HashMap<(String, String, String, u64), (u64, StatisticsRead)>;
/// Sealed Fields' Exact Full-Range Ranks by Execution, Stream and Field; a Field's Readers Share One Ranking.
pub(crate) type RankCache = HashMap<String, Arc<Mutex<Option<Vec<u8>>>>>;

/* === Structs === */

#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
    /// Read-Only Connections, So Reads Never Queue Behind a Writer Waiting on the Shared Database; None in Read Sessions.
    readers: Option<Arc<[Mutex<Connection>]>>,
    pub(crate) database: Arc<PathBuf>,
    pub(crate) snapshot_pins: Arc<Mutex<BTreeMap<String, usize>>>,
    pub(crate) projection: Arc<Mutex<Option<expressions::Projection>>>,
    pub(crate) telemetry: Arc<Mutex<telemetry::Telemetry>>,
    pub(crate) intake: Arc<Mutex<telemetry::Intake>>,
    pub(crate) settings: StorageSettings,
    /// Stream Codecs by Execution and Stream; Their Short Lock Never Waits for a Flush.
    pub(crate) codecs: Arc<Mutex<telemetry::Codecs>>,
    pub(crate) identity: Arc<str>,
    pub(crate) cancelled: Option<Arc<AtomicBool>>,

    /// Numeric Results Belong to One Finite Read and Its Nested Readers, Never the Host Store.
    pub(crate) summaries: Option<Arc<Mutex<SummaryReads>>>,

    pub(crate) sample_reads: Option<Arc<telemetry::SampleReads>>,
    /// SQLite Steps Spent Reading Records, Shared With Read Sessions So Bounded Reads Can Be Proven.
    pub(crate) evidence_steps: Arc<AtomicU64>,
    pub(crate) live_samples: Option<Arc<telemetry::LiveSamples>>,

    pub(crate) statistics: Arc<Mutex<StatisticsCache>>,
    /// Sealed Ranks Cover Immutable Values, So Unlike Summaries the Host Store Shares Them.
    pub(crate) ranks: Arc<Mutex<RankCache>>,
    pub(crate) verified: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// Frozen Catalogs Never Change, So the Host Store and Its Read Sessions Share Their Decoded Pools.
    pub(crate) frozen: Arc<frozen::FrozenCatalogs>,
    /// Every Change, Sample Admissions and Flushes Included.
    pub(crate) changed: Sender<u64>,
    /// Evidence and Lifecycle Changes; Samples Never Signal It.
    pub(crate) evidence: Sender<u64>,
    pub(crate) tally: Sender<Tally>,

    /// Parks This Store's Flush Syncs While a Story Holds It; Other Stores Never Pass It.
    #[cfg(test)]
    pub(crate) sync_gate: Arc<telemetry::SyncGate>,
}

/// Evidence Rows by Kind and Saved Samples, Kept as They Commit So Counting Them Never Reads the Store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub kinds: BTreeMap<String, u64>,
    pub samples: u64,
}

pub struct ReadCancellation {
    cancelled: Arc<AtomicBool>,
    interrupt: InterruptHandle,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Tally {
    /// Count One Execution's Rows, or Every Row, Through the Kind Index and the Telemetry Catalog.
    pub(crate) fn read(connection: &Connection, execution: Option<&str>) -> Result<Self> {
        let (kinds, samples) = match execution {
            Some(_) => (
                "SELECT kind,COUNT(*) FROM evidence WHERE execution=?1 GROUP BY kind",
                "SELECT COALESCE(SUM(b.rows),0) FROM telemetry_batches b JOIN telemetry_files f ON f.id=b.file WHERE f.execution=?1",
            ),
            None => ("SELECT kind,COUNT(*) FROM evidence GROUP BY kind", "SELECT COALESCE(SUM(rows),0) FROM telemetry_batches"),
        };
        let mut statement = connection.prepare(kinds)?;
        let kinds = statement
            .query_map(params_from_iter(execution), |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)))?
            .collect::<result::Result<_, _>>()?;
        let samples = connection.query_row(samples, params_from_iter(execution), |row| row.get::<_, i64>(0))? as u64;
        Ok(Self { kinds, samples })
    }
    pub(crate) fn remove(&mut self, removed: &Self) {
        for (kind, count) in &removed.kinds {
            if let Some(held) = self.kinds.get_mut(kind) {
                *held = held.saturating_sub(*count);
            }
        }
        self.kinds.retain(|_, count| *count > 0);
        self.samples = self.samples.saturating_sub(removed.samples);
    }
}

impl Drop for ReadCancellation {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.interrupt.interrupt();
    }
}
impl Store {
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn open(root: &Path) -> Result<Self> {
        Self::open_with(root, storage_defaults())
    }
    pub fn open_with(root: &Path, settings: StorageSettings) -> Result<Self> {
        let telemetry = telemetry::Telemetry::new(&settings)?;
        let intake = telemetry::Intake::new(settings);
        fs::create_dir_all(root)?;
        let database = root.join(DATABASE);
        let exists = database.exists();
        let occupied = fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()?.iter().any(|entry| entry.file_name() != "local.lock");
        if !exists && occupied {
            return Err(Error::Incompatible(root.display().to_string()));
        }
        let mut connection = Connection::open(&database)?;
        connection.busy_handler(Some(busy))?;
        connection.set_transaction_behavior(TransactionBehavior::Immediate);
        if exists {
            let identity: i32 = connection
                .query_row("PRAGMA application_id", [], |row| row.get(0))
                .map_err(|error| Error::Incompatible(error.to_string()))?;
            let version: i32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            if identity != APPLICATION_ID || version != FORMAT_VERSION || !crate::backend::compatible_layout(&connection)? {
                return Err(Error::Incompatible(root.display().to_string()));
            }
        } else {
            // One Transaction Creates the Schema and Stamps the Identity, So a Crash Never Leaves a Stamped, Partial Root.
            connection.execute_batch(&format!("BEGIN IMMEDIATE; PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={FORMAT_VERSION};
                CREATE TABLE administration(id TEXT PRIMARY KEY, payload BLOB NOT NULL);
                CREATE TABLE executions(id TEXT PRIMARY KEY, cycle TEXT NOT NULL, state INTEGER NOT NULL, payload BLOB NOT NULL, seal BLOB NOT NULL, case_id TEXT NOT NULL, label TEXT NOT NULL, archived INTEGER NOT NULL);
                CREATE INDEX executions_cycle ON executions(cycle,id);
                CREATE TABLE evidence(sequence INTEGER PRIMARY KEY AUTOINCREMENT, execution TEXT NOT NULL REFERENCES executions(id), cycle TEXT NOT NULL, position INTEGER NOT NULL, kind TEXT NOT NULL, ordinal INTEGER NOT NULL, payload BLOB NOT NULL, UNIQUE(execution,position));
                CREATE INDEX evidence_kind_position ON evidence(execution,kind,position);
                CREATE INDEX evidence_execution_records ON evidence(execution) WHERE kind GLOB 'record:*';
                CREATE INDEX evidence_cycle_records ON evidence(cycle) WHERE kind GLOB 'record:*';
                CREATE TABLE attempts(execution TEXT NOT NULL REFERENCES executions(id), step TEXT NOT NULL, operation TEXT NOT NULL, attempt INTEGER NOT NULL, position INTEGER NOT NULL, PRIMARY KEY(execution,step,operation,attempt,position));
                {telemetry_schema}
                CREATE TABLE streams(execution TEXT NOT NULL REFERENCES executions(id), stream TEXT NOT NULL, closed INTEGER NOT NULL, PRIMARY KEY(execution,stream));
                CREATE TABLE record_fields(execution TEXT NOT NULL, record TEXT NOT NULL, field TEXT NOT NULL, position INTEGER NOT NULL, source_ns INTEGER NOT NULL, number REAL, label TEXT, PRIMARY KEY(execution,record,field,position));
                CREATE INDEX record_fields_time ON record_fields(execution,record,field,source_ns,position);
                CREATE TABLE deletions(request TEXT PRIMARY KEY, execution TEXT NOT NULL, seal BLOB NOT NULL, response BLOB NOT NULL);
                CREATE TABLE resource_values(execution TEXT NOT NULL REFERENCES executions(id), resource TEXT NOT NULL, position INTEGER NOT NULL, payload BLOB NOT NULL, PRIMARY KEY(execution,resource,position));
                CREATE INDEX resource_values_position ON resource_values(execution,position);
                CREATE TABLE resource_requests(execution TEXT NOT NULL REFERENCES executions(id), resource TEXT NOT NULL, request TEXT NOT NULL, fingerprint BLOB NOT NULL, position INTEGER NOT NULL, PRIMARY KEY(execution,resource,request));
                COMMIT;", telemetry_schema=format_args!("{}{}",telemetry::catalog::SCHEMA,telemetry::previews::SCHEMA)))?;
        }
        connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=WAL;")?;
        fs::create_dir_all(root.join("telemetry"))?;
        telemetry::catalog::collect_garbage(root, &connection)?;
        // Empty the Folder Instead of Replacing It: Windows Keeps a Deleted Folder's Name Until Its Delete Completes.
        let spill = root.join(SPILL);
        fs::create_dir_all(&spill)?;
        for entry in fs::read_dir(&spill)? {
            let path = entry?.path();
            match if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) } {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        harmos_query::config::configure(harmos_query::config::QueryWorkspace {
            memory_bytes: settings.query_bytes.get(),
            directory: Some(spill),
            ..Default::default()
        });
        let identity_path = root.join("backend-id");
        let identity = if identity_path.exists() {
            fs::read_to_string(&identity_path)?
        } else {
            let identity = Uuid::now_v7().to_string();
            let mut file = OpenOptions::new().write(true).create_new(true).open(identity_path)?;
            file.write_all(identity.as_bytes())?;
            file.sync_all()?;
            identity
        };
        Uuid::parse_str(&identity).map_err(|_| Error::Incompatible(root.display().to_string()))?;
        let evidence_history: Option<Vec<u8>> =
            connection.query_row("SELECT payload FROM administration WHERE id='evidence-read-history'", [], |row| row.get(0)).optional()?;
        if let Some(history) = evidence_history {
            let history = History::decode(history.as_slice())?;
            if history.store != identity || Uuid::parse_str(&history.epoch).is_err() {
                return Err(Error::Incompatible(root.display().to_string()));
            }
        } else {
            let populated: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM evidence)", [], |row| row.get(0))?;
            if populated {
                return Err(Error::Incompatible(root.display().to_string()));
            }
            let history = History {
                store: identity.clone(),
                epoch: Uuid::now_v7().to_string(),
            };
            connection.execute("INSERT INTO administration VALUES('evidence-read-history',?1)", [history.encode_to_vec()])?;
        }
        if !exists {
            let history = History {
                store: identity.clone(),
                epoch: Uuid::now_v7().to_string(),
            };
            connection.execute("INSERT INTO administration VALUES('native-storage-history',?1)", [history.encode_to_vec()])?;
        }
        let native_history: Option<Vec<u8>> = connection
            .query_row("SELECT payload FROM administration WHERE id='native-storage-history'", [], |row| row.get(0))
            .optional()?;
        let native_history = native_history.ok_or_else(|| Error::Incompatible(root.display().to_string()))?;
        let native_history = History::decode(native_history.as_slice())?;
        if native_history.store != identity || Uuid::parse_str(&native_history.epoch).is_err() {
            return Err(Error::Incompatible(root.display().to_string()));
        }
        let tally = Tally::read(&connection, None)?;
        let readers = (0..READERS)
            .map(|_| {
                let mut reader = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                reader.busy_handler(Some(busy))?;
                Ok(Mutex::new(reader))
            })
            .collect::<Result<Arc<[_]>>>()?;
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
            readers: Some(readers),
            database: Arc::new(database),
            snapshot_pins: Arc::new(Mutex::new(BTreeMap::new())),
            projection: Arc::new(Mutex::new(None)),
            telemetry: Arc::new(Mutex::new(telemetry)),
            intake: Arc::new(Mutex::new(intake)),
            settings,
            codecs: Arc::default(),
            identity: identity.into(),
            cancelled: None,
            summaries: None,
            sample_reads: None,
            evidence_steps: Arc::default(),
            live_samples: None,
            statistics: Arc::new(Mutex::new(HashMap::new())),
            ranks: Arc::default(),
            verified: Arc::new(Mutex::new(HashMap::new())),
            frozen: Arc::default(),
            changed: watch::channel(0).0,
            evidence: watch::channel(0).0,
            tally: watch::channel(tally).0,
            #[cfg(test)]
            sync_gate: Arc::default(),
        };
        store.restore_intake()?;
        Ok(store)
    }
    pub(crate) fn storage_history(&self) -> Result<History> {
        let bytes: Vec<u8> =
            self.reader()?.query_row("SELECT payload FROM administration WHERE id='native-storage-history'", [], |row| row.get(0))?;
        Ok(History::decode(bytes.as_slice())?)
    }
    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        if self.cancelled.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(Error::Invalid("Read Storage: The Query Was Cancelled; Start a New Read".into()));
        }
        let connection = wait_lock(&self.connection)?;
        if self.cancelled.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(Error::Invalid("Read Storage: The Query Was Cancelled; Start a New Read".into()));
        }
        Ok(connection)
    }
    /// A Connection for Reads of Committed State; a Read Session Keeps Its Own Snapshot.
    pub(crate) fn reader(&self) -> Result<MutexGuard<'_, Connection>> {
        let Some(readers) = &self.readers else {
            return self.lock();
        };
        if let Some(reader) = readers.iter().find_map(|reader| reader.try_lock().ok()) {
            return Ok(reader);
        }
        let index = READ_TURN.fetch_add(1, Ordering::Relaxed) % readers.len();
        wait_lock(&readers[index])
    }
    pub fn read_session(&self) -> Result<(Self, ReadCancellation)> {
        let connection = Connection::open_with_flags(self.database.as_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.execute_batch("BEGIN")?;
        let interrupt = connection.get_interrupt_handle();
        let cancelled = Arc::new(AtomicBool::new(false));
        let session = Self {
            connection: Arc::new(Mutex::new(connection)),
            readers: None,
            database: self.database.clone(),
            snapshot_pins: self.snapshot_pins.clone(),
            projection: Arc::new(Mutex::new(None)),
            telemetry: self.telemetry.clone(),
            intake: self.intake.clone(),
            settings: self.settings,
            codecs: self.codecs.clone(),
            identity: self.identity.clone(),
            cancelled: Some(cancelled.clone()),
            summaries: Some(self.summaries.clone().unwrap_or_else(|| Arc::new(Mutex::new(BTreeMap::new())))),
            sample_reads: self.sample_reads.clone(),
            evidence_steps: self.evidence_steps.clone(),
            live_samples: self.live_samples.clone(),
            statistics: self.statistics.clone(),
            ranks: self.ranks.clone(),
            verified: self.verified.clone(),
            frozen: self.frozen.clone(),
            changed: self.changed.clone(),
            evidence: self.evidence.clone(),
            tally: self.tally.clone(),
            #[cfg(test)]
            sync_gate: self.sync_gate.clone(),
        };
        Ok((session, ReadCancellation { cancelled, interrupt }))
    }
    pub fn create(&self, execution: &Execution) -> Result<()> {
        self.create_executions(slice::from_ref(execution))
    }
    pub fn create_executions(&self, executions: &[Execution]) -> Result<()> {
        self.bind_executions(executions.iter().map(|execution| (execution, "", "")))
    }
    /// Admit Executions With the Case Each Runs and Its Initial Label, Atomically.
    pub fn bind_executions<'a>(&self, executions: impl IntoIterator<Item = (&'a Execution, &'a str, &'a str)>) -> Result<()> {
        let executions = executions.into_iter().collect::<Vec<_>>();
        for (execution, _, _) in &executions {
            validate_execution(execution)?;
        }
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        for (execution, case, label) in executions {
            transaction.execute(
                "INSERT INTO executions VALUES (?1,?2,0,?3,X'',?4,?5,0)",
                params![execution.identifier, execution.cycle, execution.encode_to_vec(), case, label],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
    pub fn cycle_is_sealed(&self, cycle: &str) -> Result<bool> {
        Ok(self.reader()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM executions WHERE cycle=?1) AND NOT EXISTS(SELECT 1 FROM executions WHERE cycle=?1 AND state!=2)",
            [cycle],
            |row| row.get(0),
        )?)
    }
    pub fn cycle_execution_page(&self, cycle: &str, after: &str, limit: NonZeroUsize) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut query = connection.prepare("SELECT id FROM executions WHERE cycle=?1 AND id>?2 ORDER BY id LIMIT ?3")?;
        Ok(query.query_map(params![cycle, after, limit.get() as i64], |row| row.get(0))?.collect::<result::Result<_, _>>()?)
    }
    /// The Cycle's Executions in Admission Order.
    pub fn cycle_executions(&self, cycle: &str) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT id FROM executions WHERE cycle=?1 ORDER BY rowid")?;
        Ok(statement.query_map([cycle], |row| row.get(0))?.collect::<result::Result<_, _>>()?)
    }
    /// Every Cycle That Holds an Execution.
    pub fn execution_cycles(&self) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT DISTINCT cycle FROM executions")?;
        Ok(statement.query_map([], |row| row.get(0))?.collect::<result::Result<_, _>>()?)
    }
    pub fn identifiers(&self) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT id FROM executions ORDER BY rowid")?;
        Ok(statement.query_map([], |row| row.get(0))?.collect::<result::Result<_, _>>()?)
    }
    pub fn cycle_outcomes(&self, cycle: &str) -> Result<Vec<ExecutionOutcome>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT payload FROM executions WHERE cycle=?1 ORDER BY id")?;
        let bytes = statement.query_map([cycle], |row| row.get::<_, Vec<u8>>(0))?.collect::<result::Result<Vec<_>, _>>()?;
        let mut outcomes = Vec::new();
        for payload in bytes {
            let execution = Execution::decode(payload.as_slice())?;
            outcomes.push(execution.outcome.unwrap_or_default());
        }
        Ok(outcomes)
    }
    pub fn export(&self, execution: &str) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.write_execution_archive(execution, &mut bytes, Default::default())?;
        Ok(bytes)
    }

    /// Evidence and Lifecycle Changes, Never a Sample's Admission or Flush.
    pub fn subscribe_evidence(&self) -> Receiver<u64> {
        self.evidence.subscribe()
    }
    /// The Running Evidence and Saved Sample Counts; Each Change Signals Its Receivers.
    pub fn tally(&self) -> Receiver<Tally> {
        self.tally.subscribe()
    }
    pub(crate) fn evidence_changed(&self) {
        self.evidence.send_modify(|revision| *revision += 1);
        self.changed.send_modify(|revision| *revision += 1);
    }

    pub fn require_run_open(&self, execution: &str) -> Result<()> {
        let connection = self.reader()?;
        require_open(&connection, execution)?;
        let payload: Vec<u8> = connection.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let execution = Execution::decode(payload.as_slice())?;
        if !matches!(execution.origin.and_then(|origin| origin.kind), Some(origin::Kind::PluginRun(_))) {
            return Err(Error::Invalid("Use a Live PluginRun Execution for This Host Call".into()));
        }
        Ok(())
    }
    pub fn append(&self, execution: &str, mut evidence: Evidence) -> Result<u64> {
        let mut connection = self.lock()?;
        let reserved = self.barrier(&mut connection, execution)?;
        evidence.position = reserved.take();
        let transaction = connection.transaction()?;
        insert_evidence(&transaction, execution, &evidence)?;
        transaction.commit()?;
        reserved.committed(&evidence.kind);
        self.evidence_changed();
        Ok(evidence.position)
    }
    pub fn append_requested(
        &self, execution: &str, operation: &str, request_id: &str, fingerprint: &[u8], mut evidence: Evidence,
    ) -> Result<(u64, Receipt)> {
        if request_id.is_empty() {
            return Err(Error::Invalid(format!("{operation}: Supply a Request ID")));
        }
        let mut connection = self.lock()?;
        let reserved = self.barrier(&mut connection, execution)?;
        let transaction = connection.transaction()?;
        let saved: Option<(Vec<u8>, i64)> = transaction
            .query_row(
                "SELECT fingerprint,position FROM resource_requests WHERE execution=?1 AND resource=?2 AND request=?3",
                params![execution, operation, request_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let position = if let Some((saved, position)) = saved {
            if saved != fingerprint {
                return Err(Error::Conflict(format!("{operation}: Use a New Request ID for Changed Content")));
            }
            position as u64
        } else {
            evidence.position = reserved.take();
            insert_evidence(&transaction, execution, &evidence)?;
            transaction.execute(
                "INSERT INTO resource_requests VALUES(?1,?2,?3,?4,?5)",
                params![execution, operation, request_id, fingerprint, evidence.position as i64],
            )?;
            evidence.position
        };
        transaction.commit()?;
        reserved.committed(&evidence.kind);
        self.evidence_changed();
        let durable = Position {
            history: Some(History {
                store: self.identity.to_string(),
                epoch: execution.into(),
            }),
            sequence: position,
        };
        Ok((
            position,
            Receipt {
                request_id: request_id.into(),
                accepted_at: Some(durable.clone()),
                durable_at: Some(durable),
                completed: true,
            },
        ))
    }
    pub fn open_stream(&self, execution: &str, stream: &str) -> Result<()> {
        self.open_streams(execution, &[stream.to_owned()])
    }
    pub fn sample(&self, execution: &str, sample: Sample) -> Result<u64> {
        Ok(self.sample_batch(execution, &[sample])?[0])
    }
    pub fn close_streams(&self, execution: &str) -> Result<()> {
        let mut connection = self.lock()?;
        self.finalize_samples(&mut connection, execution)
    }
    pub fn streams_closed(&self, execution: &str) -> Result<bool> {
        let connection = self.reader()?;
        let count: i64 =
            connection.query_row("SELECT COUNT(*) FROM streams WHERE execution=?1 AND closed=0", [execution], |row| row.get(0))?;
        Ok(count == 0)
    }
    pub fn close(&self, execution: &str, termination: Termination, outcome: ExecutionOutcome) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        require_open(&transaction, execution)?;
        let open: i64 =
            transaction.query_row("SELECT COUNT(*) FROM streams WHERE execution=?1 AND closed=0", [execution], |row| row.get(0))?;
        if open != 0 {
            return Err(Error::Invalid("Close Execution Streams Before Closing Evidence".into()));
        }
        let payload: Vec<u8> = transaction.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let mut value = Execution::decode(payload.as_slice())?;
        let imported = matches!(value.origin.as_ref().and_then(|origin| origin.kind.as_ref()), Some(origin::Kind::Import(_)));
        if imported && matches!(outcome.attribution, Some(execution_outcome::Attribution::Evaluated(_))) {
            return Err(Error::Invalid("Close Import: Use an Importer-Declared or Not-Evaluated Outcome".into()));
        }
        if !imported && matches!(outcome.attribution, Some(execution_outcome::Attribution::Declared(_))) {
            return Err(Error::Invalid("Close PluginRun: Use a Host-Evaluated or Not-Evaluated Outcome".into()));
        }
        value.termination = termination as i32;
        value.outcome = Some(outcome);
        transaction.execute("UPDATE executions SET state=1,payload=?2 WHERE id=?1", params![execution, value.encode_to_vec()])?;
        transaction.commit()?;
        self.retire_intake(execution)?;
        self.evidence_changed();
        self.statistics
            .lock()
            .map_err(|_| Error::Invalid("Close Execution: Restart After the Statistics Cache Failed".into()))?
            .retain(|(identifier, _, _, _), _| identifier != execution);
        Ok(())
    }
    pub fn seal(&self, execution: &str, at: Timestamp) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        let state: i32 = transaction.query_row("SELECT state FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        if state != 1 {
            return Err(Error::Invalid("Close the Execution Before Sealing It".into()));
        }
        let payload: Vec<u8> = transaction.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let mut value = Execution::decode(payload.as_slice())?;
        value.sealed_at = Some(at);
        transaction.execute("UPDATE executions SET payload=?2 WHERE id=?1", params![execution, value.encode_to_vec()])?;
        let digest = digest(&transaction, execution)?;
        transaction.execute("UPDATE executions SET state=2,seal=?2 WHERE id=?1", params![execution, digest])?;
        transaction.commit()?;
        self.verified
            .lock()
            .map_err(|_| Error::Invalid("Seal Execution: Restart After Seal Verification Failed".into()))?
            .insert(execution.into(), digest);
        self.evidence_changed();
        Ok(())
    }
    pub fn read(&self, execution: &str) -> Result<ExecutionSnapshot> {
        let connection = self.reader()?;
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) =
            connection.query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        if (!seal.is_empty() && state != 2) || (state == 2 && digest(&connection, execution)? != seal) {
            return Err(Error::Invalid("Execution Seal Does Not Match Evidence; Restore a Valid Backup".into()));
        }
        let mut evidence_query = connection.prepare("SELECT payload FROM evidence WHERE execution=?1 ORDER BY position")?;
        let evidence_bytes =
            evidence_query.query_map([execution], |row| row.get::<_, Vec<u8>>(0))?.collect::<result::Result<Vec<_>, _>>()?;
        let evidence = evidence_bytes.iter().map(|bytes| Evidence::decode(bytes.as_slice()).map_err(Error::from)).collect::<Result<_>>()?;
        if state == 2 {
            telemetry::catalog::verify_files(self.database.parent().unwrap(), &connection, execution)?;
        }
        drop(evidence_query);
        drop(connection);
        let samples = self.all_samples(execution, i64::MAX as u64)?;
        Ok(ExecutionSnapshot {
            execution: Execution::decode(payload.as_slice())?,
            state: ExecutionState::stored(state)?,
            evidence,
            samples,
            seal,
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// Insert Evidence at the Position Its Barrier Reserved, Counting It Among Its Execution's Evidence of Its Kind.
pub(crate) fn insert_evidence(transaction: &Transaction<'_>, execution: &str, evidence: &Evidence) -> Result<()> {
    require_open(transaction, execution)?;
    transaction.execute(
        "INSERT INTO evidence(execution,cycle,position,kind,ordinal,payload) VALUES (?1,(SELECT cycle FROM executions WHERE id=?1),?2,?3,
            COALESCE((SELECT ordinal FROM evidence INDEXED BY evidence_kind_position WHERE execution=?1 AND kind=?3 ORDER BY position DESC LIMIT 1),0)+1,?4)",
        params![execution, evidence.position as i64, evidence.kind, evidence.encode_to_vec()],
    )?;
    if evidence.kind == "attempt:start" {
        transaction.execute(
            "INSERT INTO attempts VALUES (?1,?2,?3,?4,?5)",
            params![execution, evidence.step, evidence.operation, evidence.attempt, evidence.position as i64],
        )?;
    }
    if let Some(kind) = evidence.kind.strip_prefix("record:") {
        let payload: Vec<u8> = transaction.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let definition = Execution::decode(payload.as_slice())?;
        let catalog = Declarations::decode(definition.catalog.as_slice())?;
        for section in &catalog.sections {
            if section.r#type != "dokime.model.v1.RecordContracts" {
                continue;
            }
            let contracts = RecordContracts::decode(section.payload.as_slice())?;
            let Some(contract) =
                contracts.records.iter().find(|contract| contract.metadata.as_ref().is_some_and(|metadata| metadata.identifier == kind))
            else {
                continue;
            };
            let Some(types) = catalog.types.clone() else {
                continue;
            };
            let Ok(pool) = DescriptorPool::from_file_descriptor_set(types) else {
                continue;
            };
            let Some(descriptor) = pool.get_message_by_name(&contract.message) else {
                continue;
            };
            let Ok(record) = RecordsAppendRequest::decode(evidence.payload.as_slice()) else {
                continue;
            };
            let Ok(row) = DynamicMessage::decode(descriptor, record.payload.as_slice()) else {
                continue;
            };
            for (field, number, label) in stream_windows::indexed_fields(&row, "") {
                transaction.execute(
                    "INSERT INTO record_fields VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![execution, kind, field, evidence.position as i64, evidence.source_ns, number, label],
                )?;
            }
        }
    }

    Ok(())
}

fn validate_execution(execution: &Execution) -> Result<()> {
    if execution.identifier.trim().is_empty() || execution.cycle.trim().is_empty() {
        return Err(Error::Invalid("Create Execution: Supply Execution and Cycle Identities".into()));
    }
    match execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
        Some(origin::Kind::PluginRun(run)) => run.validate().map_err(|error| Error::Invalid(format!("Create Execution: {error}")))?,
        Some(origin::Kind::Import(_)) => (),
        None => return Err(Error::Invalid("Create Execution: Supply a Frozen PluginRun or Import Origin".into())),
    }
    if execution.outcome.is_some() || execution.termination != Termination::Unspecified as i32 {
        return Err(Error::Invalid("Create Execution: Attribute Its Outcome When Closing Evidence".into()));
    }
    Ok(())
}

pub(crate) fn require_open(connection: &Connection, execution: &str) -> Result<()> {
    let state: Option<i32> = connection.query_row("SELECT state FROM executions WHERE id=?1", [execution], |row| row.get(0)).optional()?;
    if state != Some(0) {
        return Err(Error::Invalid("Start an Open Execution Before Writing Evidence".into()));
    }
    Ok(())
}
/// An Execution's Last Saved Position. A File's Batches Are Appended in Position Order, So Its Last Batch Holds Its Last
/// Position; Seeking It Keeps This Constant-Time However Long the Run, Since Every Evidence Append Reads It.
pub(crate) fn saved_position(connection: &Connection, execution: &str) -> Result<u64> {
    Ok(connection.query_row("SELECT MAX(COALESCE((SELECT MAX(position) FROM evidence WHERE execution=?1),0),COALESCE((SELECT MAX((SELECT b.last_position FROM telemetry_batches b WHERE b.file=f.id ORDER BY b.first_position DESC LIMIT 1)) FROM telemetry_files f WHERE f.execution=?1),0))",[execution],|row|row.get::<_,i64>(0))? as u64)
}
pub(crate) fn digest(connection: &Connection, execution: &str) -> Result<Vec<u8>> {
    let mut hash = Sha256::new();
    let payload: Vec<u8> = connection.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
    hash.update((payload.len() as u64).to_le_bytes());
    hash.update(payload);
    let mut statement = connection.prepare("SELECT position,kind,payload FROM evidence WHERE execution=?1 ORDER BY position")?;
    for row in statement.query_map([execution], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Vec<u8>>(2)?)))? {
        let (position, kind, bytes) = row?;
        hash.update(position.to_le_bytes());
        hash.update((kind.len() as u64).to_le_bytes());
        hash.update(kind.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    let mut files =
        connection.prepare("SELECT id,stream,schema_hash,length,sha256,finalized FROM telemetry_files WHERE execution=?1 ORDER BY id")?;
    for row in files.query_map([execution], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Vec<u8>>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Vec<u8>>(4)?,
            row.get::<_, i32>(5)?,
        ))
    })? {
        let (id, stream, schema, length, digest, finalized) = row?;
        for bytes in [id.as_bytes(), stream.as_bytes(), &schema, &length.to_le_bytes(), &digest, &finalized.to_le_bytes()] {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    for sql in [
        "SELECT b.file,b.offset,b.metadata_bytes,b.body_bytes,b.rows,b.sha256,b.start_ns,b.end_ns,b.first_position,b.last_position FROM telemetry_batches b JOIN telemetry_files f ON f.id=b.file WHERE f.execution=?1 ORDER BY b.file,b.offset",
        "SELECT p.file,p.field,p.through,p.start_ns,p.end_ns,p.encoding,p.payload FROM telemetry_previews p JOIN telemetry_files f ON f.id=p.file WHERE f.execution=?1 ORDER BY p.file,p.field",
    ] {
        let mut query = connection.prepare(sql)?;
        let columns = query.column_count();
        let mut rows = query.query([execution])?;
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                match row.get_ref(column)? {
                    ValueRef::Null => hash.update([0]),
                    ValueRef::Integer(value) => {
                        hash.update([1]);
                        hash.update(value.to_le_bytes());
                    }
                    ValueRef::Real(value) => {
                        hash.update([2]);
                        hash.update(value.to_le_bytes());
                    }
                    ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                        hash.update([3]);
                        hash.update((bytes.len() as u64).to_le_bytes());
                        hash.update(bytes);
                    }
                }
            }
        }
    }
    Ok(hash.finalize().to_vec())
}

/// Take a Store Lock; a Wait Hands This Tokio Worker's Other Tasks to Another Thread Instead of Stalling Them.
fn wait_lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    let failed = || Error::Invalid("Restart the Host After the Evidence Store Lock Failed".into());
    match mutex.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => off_worker(|| mutex.lock()).map_err(|_| failed()),
        Err(TryLockError::Poisoned(_)) => Err(failed()),
    }
}

/// SQLite Busy Handler: Retry Without End Like `WRITER_WAIT`, but Sleep Off the Tokio Worker So a Busy Writer
/// Never Parks the Runtime's Other Tasks.
fn busy(attempt: i32) -> bool {
    let step = BUSY_BACKOFF_MS[usize::try_from(attempt).unwrap_or(0).min(BUSY_BACKOFF_MS.len() - 1)];
    off_worker(|| std::thread::sleep(std::time::Duration::from_millis(step)));
    true
}

/// Run a Blocking Wait; on a Multi-Threaded Tokio Worker, Its Queued Tasks Move to Another Thread Meanwhile.
pub(crate) fn off_worker<T>(wait: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(wait),
        _ => wait(),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{SPILL, Store};

    // A Task Waiting on the Store Lock Must Not Hold Back the Other Tasks Queued on Its Worker.
    #[test]
    fn query_spills_stay_in_the_root_and_leftovers_go_at_open() -> crate::Result<()> {
        let root = tempfile::tempdir()?;
        drop(Store::open(root.path())?);
        let leftover = root.path().join(SPILL).join("leftover");
        std::fs::write(&leftover, b"spilled before a crash")?;
        let _store = Store::open(root.path())?;
        assert!(!leftover.exists());
        Ok(())
    }

    #[test]
    fn lock_waits_leave_the_tokio_worker_free() -> crate::Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        let (locked, holding) = std::sync::mpsc::channel();
        let holder = {
            let store = store.clone();
            std::thread::spawn(move || {
                let _held = store.lock().unwrap();
                locked.send(()).unwrap();
                std::thread::sleep(Duration::from_secs(3));
            })
        };
        holding.recv().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build()?;
        let started = Instant::now();
        let free = runtime.block_on(async {
            let waiting = store.clone();
            let blocked = tokio::spawn(async move { waiting.lock().map(|_| ()) });
            tokio::task::yield_now().await;
            let free = tokio::spawn(async move { started.elapsed() }).await.unwrap();
            blocked.await.unwrap().map(|()| free)
        })?;
        holder.join().unwrap();
        assert!(free < Duration::from_secs(1), "a queued task waited {free:?} behind a Store lock wait");
        Ok(())
    }
}

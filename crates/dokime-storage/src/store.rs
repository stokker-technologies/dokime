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
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    result, slice,
    sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError},
};

// Third Party Imports
use harmos_protocol::model::History;
use harmos_protocol::model::Position;
use harmos_protocol::model::Receipt;
use harmos_storage::{RecordInput, StorageCursor, StorageManager};
use prost::Message;
use prost_types::Timestamp;
use rusqlite::TransactionBehavior;
use rusqlite::{Connection, InterruptHandle, OpenFlags, OptionalExtension, params};
use tokio::sync::watch::{self, Receiver, Sender};
use uuid::Uuid;

// Local Imports
use crate::gate::{self, Pass, ReadGate};
use crate::settings::Settings;
use crate::telemetry::aggregates::SummaryReads;
use crate::{CycleRow, Error, Evidence, Execution, ExecutionSnapshot, ExecutionState, Result, StatisticsRead, storage_defaults};
use crate::{StorageSettings, expressions, frozen, records, telemetry};
use dokime_protocol::host::ExecutionOutcome;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::model::Termination;
use dokime_protocol::model::origin;

/* === Constants === */

/// One Database Holds Dokime's Tables and the Native Storage Backend's.
pub const DATABASE: &str = "storage.sqlite3";
/// Query Spill Files Live Beside the Data They Read; the Folder Is Emptied at Every Open.
pub(crate) const SPILL: &str = "spill";
/// Evidence (the Database, Stream Files and Spill) Lives in Its Own Folder; the Root Keeps Identity, Settings and Plugins.
pub const EVIDENCE: &str = "evidence";
/// The Host Identity, Kept at the Root So Credentials Stay Bound to It Across Evidence Resets.
pub const IDENTITY: &str = "backend-id";
/// The Folder of Plugin Bundles a Host Installs.
pub const PLUGINS: &str = "plugins";
/// The Folder of the Host's Own Logs.
pub const LOGS: &str = "logs";
/// File-backed credentials live outside the evidence reset and its archive.
pub const CREDENTIALS: &str = "credentials";
/// The File Whose Lock Makes One Host the Root's Owner.
pub const LEASE: &str = "local.lock";
/// Everything a Root Holds Beside Its Evidence; Anything Else Is Another Program's Folder.
pub const HOST_ENTRIES: &[&str] = &[
    IDENTITY,
    crate::settings::FILE,
    PLUGINS,
    LOGS,
    LEASE,
    EVIDENCE,
    #[cfg(debug_assertions)]
    CREDENTIALS,
];
pub(crate) const APPLICATION_ID: i32 = 0x444b4e58;
/// Raised on Every Layout Change; Older Roots Are Refused, Never Migrated.
pub(crate) const FORMAT_VERSION: i32 = 10;
/// Concurrent Host Reads; Each Holds One Read-Only Connection for One Query.
const READERS: usize = 4;
static READ_TURN: AtomicUsize = AtomicUsize::new(0);
/// The Evidence Store and the Native Backend Write the Same Database Through Their Own Connections. Each Waits for
/// the Other's Commit as It Would for a Shared Writer Lock (SQLite's Longest Busy Wait), Never Failing a Write as Busy.
pub(crate) const WRITER_WAIT: std::time::Duration = std::time::Duration::from_millis(i32::MAX as u64);
/// SQLite's Own Busy Backoff, in Milliseconds; Later Retries Repeat the Last Step.
const BUSY_BACKOFF_MS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];

/* === Macros === */

/* === Type Aliases === */

type StatisticsCache = HashMap<(String, String, String, u64), (u64, StatisticsRead)>;

/* === Structs === */

#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
    /// The Harmos Writer Every Fact and Sample Goes Through, Attached Once the Host Composes Storage.
    storage: Arc<OnceLock<StorageManager>>,
    /// The Runtime Storage Was Attached On; Synchronous Reads Outside Any Runtime Wait on It.
    runtime: Arc<OnceLock<tokio::runtime::Handle>>,
    /// Serializes Each Request's Replay Check, and Each Resource's Revisions, With the Write It Admits.
    pub(crate) requests: crate::serial::Serial,
    /// Read-Only Connections, So Reads Never Queue Behind a Writer Waiting on the Shared Database; None in Read Sessions.
    readers: Option<Arc<[Mutex<Connection>]>>,
    pub(crate) database: Arc<PathBuf>,
    /// The Root's `settings.toml`, Which Outlives Every Evidence Reset.
    host_settings: Arc<Settings>,
    pub(crate) snapshot_pins: Arc<Mutex<BTreeMap<String, usize>>>,
    pub(crate) projection: Arc<Mutex<Option<expressions::Projection>>>,
    pub(crate) settings: StorageSettings,
    /// Stream Codecs by Execution and Stream; Their Short Lock Never Waits for a Flush.
    pub(crate) codecs: Arc<Mutex<telemetry::Codecs>>,
    /// The Query Spill Folder This Store Configured; Released When the Last Clone Drops.
    spill: Arc<Spill>,
    /// Where Each Open Execution Stream's Samples Go, Resolved on Its First Sample.
    pub(crate) targets: Arc<Mutex<telemetry::samples::Targets>>,
    /// Samples Admitted but Not Yet Saved, in Position Order.
    pub(crate) admitted: Arc<Mutex<Vec<telemetry::samples::Admitted>>>,
    /// Last Admission per Open Execution, Including Facts Whose Caller Stopped Waiting for Durability.
    through: Arc<Mutex<HashMap<String, StorageCursor>>>,
    /// The Last Saved Position Each Source of an Execution Published in This Process, Until the Execution Closes.
    pub(crate) published: Arc<Mutex<BTreeMap<String, BTreeMap<String, u64>>>>,
    /// Names This Process's Sample Appends, So a Mutation Never Repeats Another Process's.
    pub(crate) identity: Arc<str>,
    pub(crate) cancelled: Option<Arc<AtomicBool>>,

    /// Numeric Results Belong to One Finite Read and Its Nested Readers, Never the Host Store.
    pub(crate) summaries: Option<Arc<Mutex<SummaryReads>>>,

    pub(crate) statistics: Arc<Mutex<StatisticsCache>>,
    /// Sealed Ranks Cover Immutable Values, So Unlike Summaries the Host Store Shares Them.
    pub(crate) ranks: Arc<Mutex<crate::plot_windows::RankCache>>,
    /// Open Executions' Live Plot Series, Shared by the Host Store and Its Read Sessions Until the Execution Closes.
    pub(crate) live: Arc<Mutex<crate::live_series::LiveSeries>>,
    pub(crate) verified: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// Frozen Catalogs Never Change, So the Host Store and Its Read Sessions Share Their Decoded Pools.
    pub(crate) frozen: Arc<frozen::FrozenCatalogs>,
    /// Evidence and Lifecycle Changes; Samples Never Signal It.
    pub(crate) evidence: Sender<u64>,
    pub(crate) tally: Sender<Tally>,
    /// Admits Every Read Transaction, So the Writer Can Restart an Outgrown WAL; the Native Backend Shares It.
    pub(crate) gate: Arc<ReadGate>,
    /// A Read Session's Gate Entry; Declared Last So It Leaves After the Session's Snapshot Ends.
    pass: Option<Arc<Pass>>,
}

/// A Pooled Read Connection, Admitted Through the Read Gate for as Long as It Is Held.
pub(crate) struct Reader<'a> {
    connection: MutexGuard<'a, Connection>,
    _pass: Option<Pass>,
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
    /// Count One Execution's Rows, or Every Row, Through the Kind Index and the Sample Chunk Catalog.
    pub(crate) fn read(connection: &Connection, execution: Option<&str>) -> Result<Self> {
        let samples = match execution {
            Some(execution) => connection.query_row(
                "SELECT COALESCE(SUM(c.rows),0) FROM arrow_chunks c JOIN storage_stream_files f ON f.id=c.file WHERE f.scope=?1",
                [records::scope(execution)?.as_str()],
                |row| row.get::<_, i64>(0),
            )?,
            None => connection.query_row("SELECT COALESCE(SUM(rows),0) FROM arrow_chunks", [], |row| row.get::<_, i64>(0))?,
        } as u64;
        Ok(Self {
            kinds: records::counts(connection, execution)?,
            samples,
        })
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

/// The Process-Wide Query Spill Folder a Store Configured.
struct Spill(PathBuf);

impl Drop for Spill {
    // Queries Outliving Their Store, Such as Another Store's in the Same Process, Spill to the System Folder Instead of
    // a Removed One.
    fn drop(&mut self) {
        let workspace = harmos_query::config::workspace();
        if workspace.directory.as_ref() == Some(&self.0) {
            harmos_query::config::configure(harmos_query::config::QueryWorkspace { directory: None, ..workspace });
        }
    }
}

impl Store {
    /// A Private Folder in the Root's Spill Folder, Removed When Dropped and Cleared at the Next Open After a Crash.
    pub(crate) fn scratch(&self) -> Result<tempfile::TempDir> {
        Ok(tempfile::tempdir_in(&self.spill.0)?)
    }
}

impl Drop for ReadCancellation {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.interrupt.interrupt();
    }
}
impl Deref for Reader<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.connection
    }
}

impl DerefMut for Reader<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }
}

impl Store {
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Settings That Outlive the Evidence: Preferences, Sources, Plugins and Credential Catalogs.
    pub fn host_settings(&self) -> &Settings {
        &self.host_settings
    }

    pub fn open(root: &Path) -> Result<Self> {
        Self::open_with(root, storage_defaults())
    }
    pub fn open_with(root: &Path, settings: StorageSettings) -> Result<Self> {
        // A Database at the Root Is the Layout Before Evidence Had Its Own Folder; Refuse It Like Any Older Format.
        if root.join(DATABASE).exists() {
            return Err(Error::Incompatible(root.display().to_string()));
        }
        let evidence = root.join(EVIDENCE);
        if root.is_dir() && !evidence.join(DATABASE).exists() {
            for entry in fs::read_dir(root)? {
                let name = entry?.file_name();
                if !HOST_ENTRIES.iter().any(|known| name == *known) {
                    return Err(Error::Incompatible(root.display().to_string()));
                }
            }
        }
        fs::create_dir_all(&evidence)?;
        let host_settings = Arc::new(Settings::open(root)?);
        let database = evidence.join(DATABASE);
        let exists = database.exists();
        let occupied = fs::read_dir(&evidence)?.next().transpose()?.is_some();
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
            // Free Pages Return to the Disk Incrementally After Deletes; SQLite Fixes This Before the First Table.
            connection.execute_batch("PRAGMA auto_vacuum=INCREMENTAL")?;
            // One Transaction Creates the Schema and Stamps the Identity, So a Crash Never Leaves a Stamped, Partial Root.
            connection.execute_batch(&format!("BEGIN IMMEDIATE; PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={FORMAT_VERSION};
                CREATE TABLE administration(id TEXT PRIMARY KEY, payload BLOB NOT NULL);
                CREATE TABLE executions(id TEXT PRIMARY KEY, cycle TEXT NOT NULL, state INTEGER NOT NULL, payload BLOB NOT NULL, seal BLOB NOT NULL, through INTEGER NOT NULL, case_id TEXT NOT NULL, label TEXT NOT NULL, archived INTEGER NOT NULL);
                CREATE INDEX executions_cycle ON executions(cycle,id);
                CREATE TABLE streams(execution TEXT NOT NULL REFERENCES executions(id), stream TEXT NOT NULL, closed INTEGER NOT NULL, PRIMARY KEY(execution,stream));
                CREATE TABLE deletions(request TEXT PRIMARY KEY, execution TEXT NOT NULL, seal BLOB NOT NULL, response BLOB NOT NULL);"))?;
            crate::backend::create_layout(&connection)?;
            connection.execute_batch("COMMIT")?;
        }
        connection.execute_batch(&format!(
            "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=WAL; PRAGMA journal_size_limit={};",
            settings.wal_bytes
        ))?;
        // Empty the Folder Instead of Replacing It: Windows Keeps a Deleted Folder's Name Until Its Delete Completes.
        let spill = evidence.join(SPILL);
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
            directory: Some(spill.clone()),
            ..Default::default()
        });
        let spill = Arc::new(Spill(spill));
        let identity_path = root.join(IDENTITY);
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
        if !exists {
            let history = History {
                store: identity.clone(),
                epoch: Uuid::now_v7().to_string(),
            };
            connection.execute("INSERT INTO administration VALUES('native-storage-history',?1)", [history.encode_to_vec()])?;
            // Read Cuts Name Their Own History, Replaced Whenever a Sealed Execution Is Deleted.
            let reads = History {
                store: identity.clone(),
                epoch: Uuid::now_v7().to_string(),
            };
            connection.execute("INSERT INTO administration VALUES('evidence-read-history',?1)", [reads.encode_to_vec()])?;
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
        let gate = ReadGate::new(&database, &settings);
        let store = Self {
            connection: Arc::new(Mutex::new(connection)),
            storage: Arc::default(),
            runtime: Arc::default(),
            requests: Default::default(),
            readers: Some(readers),
            database: Arc::new(database),
            host_settings,
            snapshot_pins: Arc::new(Mutex::new(BTreeMap::new())),
            projection: Arc::new(Mutex::new(None)),
            settings,
            codecs: Arc::default(),
            spill,
            targets: Arc::default(),
            admitted: Arc::default(),
            through: Arc::default(),
            published: Arc::default(),
            identity: identity.into(),
            cancelled: None,
            summaries: None,
            statistics: Arc::new(Mutex::new(HashMap::new())),
            ranks: Arc::default(),
            live: Arc::default(),
            verified: Arc::new(Mutex::new(HashMap::new())),
            frozen: Arc::default(),
            evidence: watch::channel(0).0,
            tally: watch::channel(tally).0,
            gate,
            pass: None,
        };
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
    pub(crate) fn reader(&self) -> Result<Reader<'_>> {
        let Some(readers) = &self.readers else {
            return Ok(Reader { connection: self.lock()?, _pass: None });
        };
        let pass = self.gate.pooled(gate::nested());
        let connection = match readers.iter().find_map(|reader| reader.try_lock().ok()) {
            Some(reader) => reader,
            None => wait_lock(&readers[READ_TURN.fetch_add(1, Ordering::Relaxed) % readers.len()])?,
        };
        Ok(Reader { connection, _pass: Some(pass) })
    }
    /// Parallel Plot Workers Share Cancellation and Results, Each Reading Through Its Explicit Execution Cut.
    pub fn independent_projection(&self) -> Result<Self> {
        let mut reader = self.clone();
        reader.projection = Arc::new(Mutex::new(None));
        if self.pass.is_some() {
            reader.connection = Arc::new(Mutex::new(self.read_connection()?));
        }
        Ok(reader)
    }
    fn read_connection(&self) -> Result<Connection> {
        let connection = Connection::open_with_flags(self.database.as_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // A Deferred Transaction Takes Its Snapshot at the First Read, So Read Now to Pin the Session's Cut.
        connection.execute_batch("BEGIN")?;
        connection.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |_| Ok(()))?;
        Ok(connection)
    }
    pub fn read_session(&self) -> Result<(Self, ReadCancellation)> {
        let pass = Arc::new(self.gate.session());
        let connection = self.read_connection()?;
        let interrupt = connection.get_interrupt_handle();
        let cancelled = Arc::new(AtomicBool::new(false));
        let session = Self {
            connection: Arc::new(Mutex::new(connection)),
            storage: self.storage.clone(),
            runtime: self.runtime.clone(),
            requests: self.requests.clone(),
            readers: None,
            database: self.database.clone(),
            host_settings: self.host_settings.clone(),
            snapshot_pins: self.snapshot_pins.clone(),
            projection: Arc::new(Mutex::new(None)),
            settings: self.settings,
            codecs: self.codecs.clone(),
            spill: self.spill.clone(),
            targets: self.targets.clone(),
            admitted: self.admitted.clone(),
            through: self.through.clone(),
            published: self.published.clone(),
            identity: self.identity.clone(),
            cancelled: Some(cancelled.clone()),
            summaries: Some(self.summaries.clone().unwrap_or_else(|| Arc::new(Mutex::new(BTreeMap::new())))),
            statistics: self.statistics.clone(),
            ranks: self.ranks.clone(),
            live: self.live.clone(),
            verified: self.verified.clone(),
            frozen: self.frozen.clone(),
            evidence: self.evidence.clone(),
            tally: self.tally.clone(),
            gate: self.gate.clone(),
            pass: Some(pass),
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
                "INSERT INTO executions VALUES (?1,?2,0,?3,X'',0,?4,?5,0)",
                params![execution.identifier, execution.cycle, execution.encode_to_vec(), case, label],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
    /// Record Who Started an Open Execution When It Differs From Who Created It.
    pub fn record_operator(&self, execution: &str, operator: &str) -> Result<()> {
        let connection = self.lock()?;
        require_open(&connection, execution)?;
        let payload: Vec<u8> = connection.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let mut value = Execution::decode(payload.as_slice())?;
        if !matches!(value.origin.as_ref().and_then(|origin| origin.kind.as_ref()), Some(origin::Kind::PluginRun(_)))
            || self.readable_position(&connection, execution)? != 0
        {
            return Err(Error::Invalid("Name the Operator: Select an Unstarted Plugin Execution".into()));
        }
        value.operator = operator.into();
        connection.execute("UPDATE executions SET payload=?2 WHERE id=?1", params![execution, value.encode_to_vec()])?;
        self.evidence_changed();
        Ok(())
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
    /// The Cycle's Executions in Admission Order With Their Case Bindings, in One Indexed Read.
    pub fn cycle_rows(&self, cycle: &str) -> Result<Vec<CycleRow>> {
        let connection = self.reader()?;
        let mut statement =
            connection.prepare("SELECT state,payload,seal,case_id,archived,label FROM executions WHERE cycle=?1 ORDER BY rowid")?;
        let rows = statement
            .query_map([cycle], |row| {
                Ok((row.get::<_, i32>(0)?, row.get::<_, Vec<u8>>(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
            })?
            .collect::<result::Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(state, payload, seal, case_id, archived, label)| {
                Ok(CycleRow {
                    snapshot: ExecutionSnapshot {
                        execution: Execution::decode(payload.as_slice())?,
                        state: ExecutionState::stored(state)?,
                        evidence: Vec::new(),
                        samples: Vec::new(),
                        seal,
                    },
                    case_id,
                    label,
                    archived,
                })
            })
            .collect()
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

    /// Evidence and Lifecycle Changes, Never a Sample's Admission or Flush.
    pub fn subscribe_evidence(&self) -> Receiver<u64> {
        self.evidence.subscribe()
    }
    /// The Running Evidence and Saved Sample Counts; Every Change, Saved Samples and Lifecycle Included, Signals Its Receivers.
    pub fn tally(&self) -> Receiver<Tally> {
        self.tally.subscribe()
    }
    pub(crate) fn evidence_changed(&self) {
        self.evidence.send_modify(|revision| *revision += 1);
        self.tally.send_modify(|_| ());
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
    /// Attach the Harmos Writer of This Store's Backend; Every Fact and Sample Is Admitted Through It.
    pub async fn attach(&self, storage: &StorageManager) -> Result<()> {
        let (key, schema) = records::schema();
        if storage.lookup_schema(key).await.is_err() {
            storage.write_schema(key.clone(), schema.clone()).await?;
        }
        self.storage.set(storage.clone()).map_err(|_| Error::Invalid("Attach Storage: Attach Each Store Once".into()))?;
        let _ = self.runtime.set(tokio::runtime::Handle::current());
        self.follow_saved(storage.clone());
        Ok(())
    }
    /// Wait on a Storage Read From Synchronous Code: Off a Multi-Threaded Worker, or on the Attached Runtime Outside Any.
    ///
    /// A single-threaded runtime cannot run the read while its only thread waits for it, so reads there are refused.
    pub(crate) fn block<T>(&self, future: impl std::future::Future<Output = T>) -> Result<T> {
        // A Session's Storage Reads Nest in Its Own Gate Entry, So They Pass a Drain That Waits on That Entry.
        let _nested = self.pass.as_ref().map(|_| gate::Nested::new());
        match tokio::runtime::Handle::try_current() {
            Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread => {
                Err(Error::Invalid("Read Samples: Read From a Multi-Threaded Runtime or a Blocking Task".into()))
            }
            Ok(handle) => Ok(tokio::task::block_in_place(|| handle.block_on(future))),
            Err(_) => Ok(self
                .runtime
                .get()
                .ok_or_else(|| Error::Invalid("Read Samples: Start the Host's Storage First".into()))?
                .block_on(future)),
        }
    }
    /// An Execution's Last Position Reads See: Its Last Saved Row, Within the Cut Storage Reported Saved, Which
    /// Trails the Backend's Commit Until Its Acknowledgement Lands.
    pub(crate) fn readable_position(&self, connection: &Connection, execution: &str) -> Result<u64> {
        let saved = saved_position(connection, execution)?;
        Ok(self.storage.get().map_or(saved, |storage| saved.min(storage.get_saved_position().sequence)))
    }
    pub fn storage(&self) -> Result<&StorageManager> {
        self.storage.get().ok_or_else(|| Error::Invalid("Write Evidence: Start the Host's Storage First".into()))
    }
    pub(crate) fn remember_admission(&self, execution: &str, through: &StorageCursor) -> Result<()> {
        let mut admissions = wait_lock(&self.through)?;
        if let Some(last) = admissions.get_mut(execution) {
            last.sequence = last.sequence.max(through.sequence);
        } else {
            admissions.insert(execution.into(), through.clone());
        }
        Ok(())
    }
    async fn saved(&self, through: &StorageCursor) -> Result<()> {
        // An Awaited Write Saves at Once; Concurrent Writers Share the Flush That Covers Them, and Unawaited Samples Keep
        // the Configured Flush Interval.
        let storage = self.storage()?;
        if storage.status().saved.sequence < through.sequence {
            storage.flush_until(through).await?;
        }
        Ok(())
    }
    /// Save What an Execution Admitted So Far, So Its Next Read Sees It.
    pub async fn save_samples(&self, execution: &str) -> Result<()> {
        let through = wait_lock(&self.through)?.get(execution).cloned();
        if let Some(through) = through {
            self.saved(&through).await?;
            self.saved_through(through.sequence);
        }
        Ok(())
    }
    /// Save Everything Admitted So Far Now, Without Waiting for the Next Flush.
    pub async fn flush(&self) -> Result<u64> {
        Ok(self.storage()?.flush().await?.sequence)
    }
    pub(crate) async fn save_records(&self, execution: &str, inputs: Vec<RecordInput>) -> Result<u64> {
        let through = self.storage()?.append_records(inputs).await?;
        self.remember_admission(execution, &through)?;
        self.saved(&through).await?;
        Ok(through.sequence)
    }
    /// Admit Facts to an Open Execution and Return Each One's Position Once Saved.
    pub async fn append_all(&self, execution: &str, evidence: &[Evidence]) -> Result<Vec<u64>> {
        if evidence.is_empty() {
            return Ok(Vec::new());
        }
        require_open(&*self.reader()?, execution)?;
        let inputs = evidence.iter().map(|evidence| records::input(execution, evidence, None, "")).collect::<Result<Vec<_>>>()?;
        let through = self.save_records(execution, inputs).await?;
        self.committed(evidence.iter().map(|evidence| evidence.kind.as_str()));
        let first = through + 1 - evidence.len() as u64;
        Ok((first..=through).collect())
    }
    pub async fn append(&self, execution: &str, evidence: Evidence) -> Result<u64> {
        Ok(self.append_all(execution, slice::from_ref(&evidence)).await?[0])
    }
    /// Admit One Fact for a Request, or Return the Fact the Same Request Already Admitted.
    ///
    /// Only replays of the same request wait on one another; `fingerprint` names the request's content and is stored as
    /// its digest.
    pub async fn append_requested(
        &self, execution: &str, operation: &str, request_id: &str, fingerprint: &[u8], evidence: Evidence,
    ) -> Result<(u64, Receipt)> {
        if request_id.is_empty() {
            return Err(Error::Invalid(format!("{operation}: Supply a Request ID")));
        }
        let request = records::request(operation, request_id);
        let fingerprint = records::fingerprint(fingerprint);
        let _serial = self.requests.lock(format!("{execution}\n{}", request.as_str())).await;
        let saved = records::requested(&*self.reader()?, execution, &request)?;
        let position = if let Some(saved) = saved {
            if saved.fingerprint != fingerprint {
                return Err(Error::Conflict(format!("{operation}: Use a New Request ID for Changed Content")));
            }
            saved.evidence.position
        } else {
            require_open(&*self.reader()?, execution)?;
            let input = records::input(execution, &evidence, Some((request, &fingerprint)), "")?;
            let through = self.save_records(execution, vec![input]).await?;
            self.committed([evidence.kind.as_str()]);
            through
        };
        Ok((position, self.receipt(request_id, execution, position)))
    }
    /// A Completed Receipt for a Request Saved at a Position.
    pub(crate) fn receipt(&self, request_id: &str, execution: &str, position: u64) -> Receipt {
        let durable = Position {
            history: Some(History {
                store: self.identity.to_string(),
                epoch: execution.into(),
            }),
            sequence: position,
        };
        Receipt {
            request_id: request_id.into(),
            accepted_at: Some(durable.clone()),
            durable_at: Some(durable),
            completed: true,
        }
    }
    /// Count Saved Facts by Kind and Signal Their Readers.
    pub(crate) fn committed<'a>(&self, kinds: impl IntoIterator<Item = &'a str>) {
        self.tally.send_modify(|tally| {
            for kind in kinds {
                *tally.kinds.entry(kind.to_owned()).or_default() += 1;
            }
        });
        self.evidence_changed();
    }
    /// Save This Execution's Final Facts and Samples Without Flushing a Sibling's Later Admissions.
    pub async fn close(&self, execution: &str, termination: Termination, outcome: ExecutionOutcome) -> Result<()> {
        let through = wait_lock(&self.through)?.get(execution).cloned();
        if let Some(through) = through {
            self.saved(&through).await?;
        }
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
        let through = saved_position(&transaction, execution)?;
        transaction.execute(
            "UPDATE executions SET state=1,payload=?2,through=?3 WHERE id=?1",
            params![execution, value.encode_to_vec(), through as i64],
        )?;
        transaction.commit()?;
        wait_lock(&self.through)?.remove(execution);
        self.published
            .lock()
            .map_err(|_| Error::Invalid("Close Execution: Restart After the Published Positions Failed".into()))?
            .remove(execution);
        self.evidence_changed();
        self.statistics
            .lock()
            .map_err(|_| Error::Invalid("Close Execution: Restart After the Statistics Cache Failed".into()))?
            .retain(|(identifier, _, _, _), _| identifier != execution);
        self.live
            .lock()
            .map_err(|_| Error::Invalid("Close Execution: Restart After the Live Series Cache Failed".into()))?
            .forget(execution);
        Ok(())
    }
    /// Seal a Closed Execution: Its Digest Is Computed in Parallel Off the Writer, Then One Short Write Flips Its State.
    pub fn seal(&self, execution: &str, at: Timestamp) -> Result<()> {
        let (state, payload): (i32, Vec<u8>) =
            self.reader()?
                .query_row("SELECT state,payload FROM executions WHERE id=?1", [execution], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if state != 1 {
            return Err(Error::Invalid("Close the Execution Before Sealing It".into()));
        }
        let mut value = Execution::decode(payload.as_slice())?;
        value.sealed_at = Some(at);
        let sealed = value.encode_to_vec();
        let digest = self.seal_digest(execution, &sealed)?;
        let changed = self.lock()?.execute(
            "UPDATE executions SET state=2,payload=?2,seal=?3 WHERE id=?1 AND state=1 AND payload=?4",
            params![execution, sealed, digest, payload],
        )?;
        if changed != 1 {
            return Err(Error::Conflict("Seal Execution: The Execution Changed While Sealing; Seal It Again".into()));
        }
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
        if !seal.is_empty() && state != 2 {
            return Err(Error::Invalid("Execution Seal Does Not Match Evidence; Restore a Valid Backup".into()));
        }
        let evidence = records::read(&connection, &records::Selection::all(execution, i64::MAX as u64))?;
        drop(connection);
        if state == 2 && !self.verify_seal(execution, &payload, &seal)? {
            return Err(Error::Invalid("Execution Seal Does Not Match Evidence; Restore a Valid Backup".into()));
        }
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
/// An Execution's Last Saved Position: Its Newest Fact or, Through the Seek on Each File's Last Chunk, Sample.
pub(crate) fn saved_position(connection: &Connection, execution: &str) -> Result<u64> {
    let samples = connection
        .prepare_cached(
            "SELECT COALESCE(MAX((SELECT c.last FROM arrow_chunks c WHERE c.file=f.id ORDER BY c.first DESC LIMIT 1)),0) FROM storage_stream_files f WHERE f.scope=?1",
        )?
        .query_row([records::scope(execution)?.as_str()], |row| row.get::<_, i64>(0))? as u64;
    Ok(records::last(connection, execution)?.max(samples))
}
/// Take a Store Lock; a Wait Hands This Tokio Worker's Other Tasks to Another Thread Instead of Stalling Them.
pub(crate) fn wait_lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    let failed = || Error::Invalid("Restart the Host After the Evidence Store Lock Failed".into());
    match mutex.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => off_worker(|| mutex.lock()).map_err(|_| failed()),
        Err(TryLockError::Poisoned(_)) => Err(failed()),
    }
}

/// SQLite Busy Handler: Retry Without End Like `WRITER_WAIT`, but Sleep Off the Tokio Worker So a Busy Writer
/// Never Parks the Runtime's Other Tasks.
pub(crate) fn busy(attempt: i32) -> bool {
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
        let leftover = root.path().join(super::EVIDENCE).join(SPILL).join("leftover");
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

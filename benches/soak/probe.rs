/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Process and Storage Footprints Sampled While the Soak Runs

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs;
use std::path::{Path, PathBuf};

// Third Party Imports

// Local Imports
use dokime_storage::{DATABASE, EVIDENCE};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Process at One Instant; Private Bytes Track Heap Growth, Resident Bytes What the OS Keeps in RAM.
#[derive(Clone, Copy, Debug, Default)]
pub struct Footprint {
    pub resident: u64,
    pub private: u64,
    pub handles: u64,
    pub threads: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

#[cfg(target_os = "linux")]
pub fn footprint(pid: u32) -> Option<Footprint> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
    };
    Some(Footprint {
        resident: field("VmRSS:")? * 1024,
        // Anonymous Resident Memory Is the Heap and Stacks, Without Mapped Files.
        private: field("RssAnon:")? * 1024,
        handles: fs::read_dir(format!("/proc/{pid}/fd")).ok()?.count() as u64,
        threads: field("Threads:")?,
    })
}

#[cfg(target_os = "windows")]
pub fn footprint(pid: u32) -> Option<Footprint> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::{GetProcessHandleCount, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};

    // SAFETY: Every Handle Opened Here Is Closed Before Returning, and the Out Structures Carry Their Sizes.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let mut handles = 0;
        let read = GetProcessMemoryInfo(process, (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(), counters.cb) != 0
            && GetProcessHandleCount(process, &mut handles) != 0;
        CloseHandle(process);
        if !read {
            return None;
        }
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut threads = 0;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            if entry.th32ProcessID == pid {
                threads = u64::from(entry.cntThreads);
                break;
            }
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        Some(Footprint {
            resident: counters.WorkingSetSize as u64,
            private: counters.PrivateUsage as u64,
            handles: u64::from(handles),
            threads,
        })
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn footprint(_: u32) -> Option<Footprint> {
    None
}

/// A File's Bytes, or Zero While It Does Not Exist.
pub fn size(path: &Path) -> u64 {
    fs::metadata(path).map(|metadata| metadata.len()).unwrap_or_default()
}

/// The Host Root's Database.
pub fn database(root: &Path) -> PathBuf {
    root.join(EVIDENCE).join(DATABASE)
}

/// The Database's Write-Ahead Log.
pub fn wal(root: &Path) -> PathBuf {
    root.join(EVIDENCE).join(format!("{DATABASE}-wal"))
}

/// Retained Read Views Still Stored, Read Beside the Running Host; Zero When the Database Is Busy.
pub fn views(root: &Path) -> u64 {
    let count = || {
        let database = rusqlite::Connection::open_with_flags(database(root), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        database.query_row(
            "SELECT COUNT(*) FROM storage_files WHERE id LIKE 'view/%' AND id NOT IN (SELECT id FROM deleted_files)",
            [],
            |row| row.get::<_, i64>(0),
        )
    };
    count().map_or(0, |count| count as u64)
}

/// Bytes and Files Under a Directory, Skipping Entries That Vanish Mid-Walk.
pub fn tree(root: &Path) -> (u64, u64) {
    let mut pending = vec![root.to_path_buf()];
    let (mut bytes, mut files) = (0, 0);
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            match entry.metadata() {
                Ok(metadata) if metadata.is_dir() => pending.push(entry.path()),
                Ok(metadata) => {
                    bytes += metadata.len();
                    files += 1;
                }
                Err(_) => {}
            }
        }
    }
    (bytes, files)
}

/* === Private Functions === */

/* === Tests === */

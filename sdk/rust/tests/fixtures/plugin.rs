/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Public SDK Consumer

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::{env, io};

// Third Party Imports

// Local Imports
use dokime::operations::{Context, Operation};
use dokime::pages::{Act, Page, PageAction, PageFuture, PageSection, PluginActionReply, PluginStatus, Status};
use dokime::plugin::{Plugin, State};
use dokime::sync::{SyncFile, SyncFiles, SyncFuture, SyncPage, SyncStore};
use dokime::{Error, Metadata, Result, SecretDeclaration, Visibility};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct ExamplePlugin {
    greeting: String,
}

/// The Fixture Page's Buttons: Save or Forget the Token Its Status Line Reports.
enum Account {
    SignIn,
    SignOut,
}

/// The Fixture Page's Status Line, Read From the Saved Token.
struct Signed;

/// A Shared Store Kept in One Folder, Which Every Host Launching This Fixture Names Through the Same Variable.
struct FolderFiles {
    root: PathBuf,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

impl FolderFiles {
    fn path(&self, relative: &str) -> Result<PathBuf> {
        let relative = Path::new(relative);
        if !relative.components().all(|component| matches!(component, Component::Normal(_))) {
            return Err(Error::Invalid(format!("Sync: Name a Relative Path Inside the Store, Not {}", relative.display())));
        }
        Ok(self.root.join(relative))
    }
}

impl SyncFiles for FolderFiles {
    fn write<'a>(&'a self, _context: &'a Context, path: &'a str, offset: u64, data: Vec<u8>, _finish: bool) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            let path = self.path(path)?;
            fs::create_dir_all(path.parent().expect("a stored file has a folder")).map_err(failure)?;
            let mut file = OpenOptions::new().create(true).write(true).truncate(offset == 0).open(&path).map_err(failure)?;
            file.seek(SeekFrom::Start(offset)).map_err(failure)?;
            file.write_all(&data).map_err(failure)
        })
    }
    fn read<'a>(&'a self, _context: &'a Context, path: &'a str, offset: u64, max_bytes: u32) -> SyncFuture<'a, Vec<u8>> {
        Box::pin(async move {
            let mut file = fs::File::open(self.path(path)?).map_err(failure)?;
            file.seek(SeekFrom::Start(offset)).map_err(failure)?;
            let mut data = Vec::new();
            file.take(u64::from(max_bytes)).read_to_end(&mut data).map_err(failure)?;
            Ok(data)
        })
    }
    fn list<'a>(&'a self, _context: &'a Context, prefix: &'a str, _page_token: &'a str) -> SyncFuture<'a, SyncPage> {
        Box::pin(async move {
            let mut files = Vec::new();
            let mut folders = vec![self.root.clone()];
            while let Some(folder) = folders.pop() {
                let entries = match fs::read_dir(&folder) {
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    entries => entries.map_err(failure)?,
                };
                for entry in entries {
                    let entry = entry.map_err(failure)?;
                    if entry.file_type().map_err(failure)?.is_dir() {
                        folders.push(entry.path());
                        continue;
                    }
                    let relative =
                        entry.path().strip_prefix(&self.root).expect("listed under the root").to_string_lossy().replace('\\', "/");
                    if relative.starts_with(prefix) {
                        files.push(SyncFile {
                            path: relative,
                            length: entry.metadata().map_err(failure)?.len(),
                            modified: None,
                        });
                    }
                }
            }
            Ok(SyncPage { files, next_page_token: String::new() })
        })
    }
    fn rename<'a>(&'a self, _context: &'a Context, from: &'a str, to: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move { fs::rename(self.path(from)?, self.path(to)?).map_err(failure) })
    }
    fn delete<'a>(&'a self, _context: &'a Context, path: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(async move {
            match fs::remove_file(self.path(path)?) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(failure(error)),
                _ => Ok(()),
            }
        })
    }
}

/// The Secret the Fixture Page Saves Itself.
const TOKEN: &str = "example.token";

impl Act for Account {
    fn act<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginActionReply> {
        Box::pin(async move {
            match self {
                Self::SignIn => {
                    context.save_secret(TOKEN, "tester").await?;
                    Ok(PluginActionReply {
                        open_url: "https://example.com/sign-in".into(),
                        message: "Finish signing in".into(),
                    })
                }
                Self::SignOut => {
                    context.delete_secret(TOKEN).await?;
                    Ok(PluginActionReply::default())
                }
            }
        })
    }
}

impl Status for Signed {
    fn status<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginStatus> {
        Box::pin(async move {
            Ok(match context.secret(TOKEN).await {
                Ok(token) => PluginStatus {
                    summary: format!("Signed in as {}", String::from_utf8_lossy(&token)),
                    attention: false,
                },
                Err(_) => PluginStatus {
                    summary: "Not signed in".into(),
                    attention: true,
                },
            })
        })
    }
}

fn failure(error: io::Error) -> Error {
    Error::Invalid(format!("Sync Through the Folder Store: {error}"))
}

fn main() -> Result<()> {
    let ping = Operation::new("example.ping", Visibility::Public, async |ctx: &Context, request: String| {
        let plugin = ctx.plugin::<ExamplePlugin>()?;
        if plugin.greeting != "Ready" {
            return Err(dokime::Error::Invalid("Invoke Echo: Initialize the Plugin State".into()));
        }
        Ok(request)
    });
    // Hosts That Exercise Plugin Pages Name This Variable; Others See the Plain Fixture.
    let paged = env::var_os("DOKIME_PAGE_FIXTURE").is_some();
    let account = PageSection {
        description: "Sign in to the example service.".into(),
        secrets: vec![TOKEN.into()],
        actions: vec![
            PageAction {
                label: "Sign In".into(),
                description: String::new(),
                run: Arc::new(Account::SignIn),
            },
            PageAction {
                label: "Sign Out".into(),
                description: String::new(),
                run: Arc::new(Account::SignOut),
            },
        ],
        status: Some(Arc::new(Signed)),
        ..PageSection::new("Account")
    };
    let token = SecretDeclaration {
        metadata: Some(Metadata {
            identifier: TOKEN.into(),
            label: "Example Token".into(),
            ..Default::default()
        }),
        required: false,
        default: None,
    };
    Plugin {
        state: State::new(ExamplePlugin { greeting: "Ready".into() }),
        secrets: if paged { vec![token] } else { Vec::new() },
        page: paged.then(|| Page { sections: vec![account] }),
        operations: vec![ping],
        store: env::var_os("DOKIME_SYNC_FIXTURE_ROOT").map(|root| SyncStore {
            label: "Shared Folder".into(),
            files: Arc::new(FolderFiles { root: root.into() }),
            tables: None,
        }),
        ..Plugin::of::<ExamplePlugin>("0.1.0")
    }
    .run()
}

/* === Tests === */

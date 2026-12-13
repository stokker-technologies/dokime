/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Microsoft Fabric Plugin: a Lakehouse Folder Every Tester's Dokime Syncs Through

/* === Modules === */

pub mod entra;
pub mod onelake;
pub mod signin;
pub mod tables;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

// Third Party Imports

// Local Imports
use dokime::operations::Context;
use dokime::pages::{Act, Page, PageAction, PageFuture, PageSection, PluginActionReply, PluginStatus, Status};
use dokime::plugin::Plugin;
use dokime::sync::{SyncFiles, SyncFuture, SyncPage, SyncStore, SyncTables};
use dokime::{Declarations, Error, Metadata, Result, SecretDeclaration, SettingDeclaration, SettingValue, setting_value};
use entra::{Credential, SignIn, Tokens};
use onelake::{Folder, Location};
use signin::{App, Progress, Sessions};

/* === Constants === */

pub const IDENTIFIER: &str = "fabric";
pub const STORE_URL: &str = "store_url";
pub const TABLES_URL: &str = "tables_url";
/// The Folder Beside the Landing Zone Where Each Parquet File Is Written Before It Appears in Its Table.
const STAGING: &str = "_dokime";
pub const TENANT: &str = "tenant";
pub const CLIENT_ID: &str = "client_id";
pub const AUTHORITY: &str = "authority";
/// The Refresh Token a Tester's Own Microsoft Sign-In Saved.
pub const REFRESH_TOKEN: &str = "fabric.refresh_token";
/// An Unattended Lab Machine's App Registration Secret.
pub const CLIENT_SECRET: &str = "fabric.client_secret";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Shared Store on OneLake; Each Call Reads the Current Settings and Sign-In.
pub struct Fabric {
    http: reqwest::Client,
    tokens: Tokens,
    sessions: Sessions,
    /// Table Folders Whose `_metadata.json` This Process Already Wrote.
    described: Mutex<HashSet<String>>,
}

/// A Button on the Plugin's Page.
struct Button {
    fabric: Arc<Fabric>,
    press: Press,
}

/// The Sign-In Line on the Plugin's Page.
struct Account(Arc<Fabric>);

/* === Enums === */

enum Press {
    /// Sign In in the Browser on This Machine.
    Browser,
    /// Sign In With a Code on Any Device, When the Plugin Runs on Another Machine.
    Device,
    SignOut,
}

/* === Traits === */

/* === Implementations === */

impl Fabric {
    pub fn new() -> Result<Self> {
        // Every TLS Client in the Plugin Uses the Same Provider.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http =
            reqwest::Client::builder().build().map_err(|source| Error::Invalid(format!("Start the Microsoft Fabric Plugin: {source}")))?;
        Ok(Self {
            http,
            tokens: Tokens::default(),
            sessions: Sessions::default(),
            described: Mutex::default(),
        })
    }

    /// Save a Finished Sign-In Into Secret Storage, Which Only a Live Call Can Reach.
    async fn adopt(&self, context: &Context) -> Result<()> {
        if let Some(account) = self.sessions.take_signed() {
            context.save_secret(REFRESH_TOKEN, &account.refresh_token).await?;
            self.tokens.forget().await;
        }
        Ok(())
    }

    async fn press(&self, context: &Context, press: &Press) -> Result<PluginActionReply> {
        match press {
            Press::Browser => self.sessions.browser(&self.http, &app(context).await?).await,
            Press::Device => self.sessions.device(&self.http, &app(context).await?).await,
            Press::SignOut => {
                self.sessions.reset();
                self.tokens.forget().await;
                if context.secret(REFRESH_TOKEN).await.is_ok() {
                    context.delete_secret(REFRESH_TOKEN).await?;
                }
                Ok(PluginActionReply {
                    open_url: String::new(),
                    message: "Signed out of Microsoft Fabric.".into(),
                })
            }
        }
    }

    async fn status(&self, context: &Context) -> PluginStatus {
        let line = |summary: String, attention: bool| PluginStatus { summary, attention };
        if let Err(error) = self.adopt(context).await {
            return line(format!("Save the Sign-In: {error}"), true);
        }
        match self.sessions.progress() {
            Progress::Waiting(hint) => return line(hint, false),
            Progress::Failed(failure) => return line(failure, true),
            Progress::Idle | Progress::Signed(_) => {}
        }
        let sign_in = match sign_in(context).await {
            Ok(sign_in) => sign_in,
            Err(error) => return line(error.to_string(), true),
        };
        match (self.tokens.account(&self.http, &sign_in).await, &sign_in.credential) {
            (Ok(_), Credential::ServicePrincipal { .. }) => line("Signed in with the app secret".into(), false),
            (Ok(account), Credential::Tester { .. }) if account.is_empty() => line("Signed in".into(), false),
            (Ok(account), Credential::Tester { .. }) => line(format!("Signed in as {account}"), false),
            (Err(error), _) => line(error.to_string(), true),
        }
    }

    async fn folder<T>(&self, context: &Context, call: impl AsyncFnOnce(&Folder<'_>) -> Result<T>) -> Result<T> {
        let location = Location::parse(&text(context, STORE_URL).await?)?;
        self.at(context, &location, call).await
    }

    async fn at<T>(&self, context: &Context, location: &Location, call: impl AsyncFnOnce(&Folder<'_>) -> Result<T>) -> Result<T> {
        self.adopt(context).await?;
        let sign_in = sign_in(context).await?;
        let folder = Folder {
            http: &self.http,
            tokens: &self.tokens,
            sign_in: &sign_in,
            location,
        };
        call(&folder).await
    }

    /// Land One Publication in the Mirrored Database; Without a Landing Zone Configured, Power BI Tables Are Off.
    async fn publish(&self, context: &Context, table: &str, keys: &[String], data: Vec<u8>, name: &str) -> Result<()> {
        let url = text(context, TABLES_URL).await?;
        if url.is_empty() {
            return Ok(());
        }
        let (files, zone) = Location::parse(&url)?.parent()?;
        let file = tables::parquet(&data)?;
        let described = self.described.lock().expect("described tables").contains(table);
        self.at(context, &files, async |folder| {
            if !described {
                folder.write(&format!("{zone}/{table}/_metadata.json"), 0, tables::metadata(keys), true).await?;
            }
            // Fabric Reads Every File It Sees in a Table Folder, So a File Appears There Only Once Written Whole.
            let staged = format!("{STAGING}/{name}.parquet");
            folder.write(&staged, 0, file, true).await?;
            folder.rename(&staged, &format!("{zone}/{table}/{name}.parquet")).await
        })
        .await?;
        self.described.lock().expect("described tables").insert(table.into());
        Ok(())
    }
}

impl SyncFiles for Fabric {
    fn write<'a>(&'a self, context: &'a Context, path: &'a str, offset: u64, data: Vec<u8>, finish: bool) -> SyncFuture<'a, ()> {
        Box::pin(self.folder(context, async move |folder| folder.write(path, offset, data, finish).await))
    }
    fn read<'a>(&'a self, context: &'a Context, path: &'a str, offset: u64, max_bytes: u32) -> SyncFuture<'a, Vec<u8>> {
        Box::pin(self.folder(context, async move |folder| folder.read(path, offset, max_bytes).await))
    }
    fn list<'a>(&'a self, context: &'a Context, prefix: &'a str, page_token: &'a str) -> SyncFuture<'a, SyncPage> {
        Box::pin(self.folder(context, async move |folder| folder.list(prefix, page_token).await))
    }
    fn rename<'a>(&'a self, context: &'a Context, from: &'a str, to: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(self.folder(context, async move |folder| folder.rename(from, to).await))
    }
    fn delete<'a>(&'a self, context: &'a Context, path: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(self.folder(context, async move |folder| folder.delete(path).await))
    }
}

impl SyncTables for Fabric {
    fn publish<'a>(&'a self, context: &'a Context, table: &'a str, keys: &'a [String], data: Vec<u8>, name: &'a str) -> SyncFuture<'a, ()> {
        Box::pin(Fabric::publish(self, context, table, keys, data, name))
    }
}

impl Act for Button {
    fn act<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginActionReply> {
        Box::pin(self.fabric.press(context, &self.press))
    }
}

impl Status for Account {
    fn status<'a>(&'a self, context: &'a Context) -> PageFuture<'a, PluginStatus> {
        Box::pin(async move { Ok(self.0.status(context).await) })
    }
}

/* === Public Functions === */

/// The Plugin: Its Settings, Its Sign-In Secrets and the Shared Store It Offers.
pub fn plugin() -> Result<Plugin> {
    let fabric = Arc::new(Fabric::new()?);
    let button = |label: &str, description: &str, press: Press| PageAction {
        label: label.into(),
        description: description.into(),
        run: Arc::new(Button { fabric: fabric.clone(), press }),
    };
    let store = PageSection {
        description: "The Lakehouse folder every tester's Dokime syncs through.".into(),
        settings: vec![STORE_URL.into()],
        ..PageSection::new("Shared Store")
    };
    let reporting = PageSection {
        description: "The mirrored database Power BI reads, where Dokime lands a table row for every execution this machine runs.".into(),
        settings: vec![TABLES_URL.into()],
        ..PageSection::new("Power BI")
    };
    let account = PageSection {
        description: "Sign in with your work account, or save an app secret on an unattended lab machine.".into(),
        settings: vec![TENANT.into(), CLIENT_ID.into(), AUTHORITY.into()],
        secrets: vec![CLIENT_SECRET.into()],
        actions: vec![
            button("Sign In", "Sign in with your work account in the browser.", Press::Browser),
            button("Sign In With a Code", "Sign in on any device with a short code, when Dokime runs on another machine.", Press::Device),
            button("Sign Out", "Forget your sign-in on this machine.", Press::SignOut),
        ],
        status: Some(Arc::new(Account(fabric.clone()))),
        ..PageSection::new("Microsoft Account")
    };
    Ok(Plugin {
        id: IDENTIFIER.into(),
        settings: vec![
            setting(
                STORE_URL,
                "Shared Store",
                "OneLake URL of the Lakehouse folder every tester syncs through, such as https://onelake.dfs.fabric.microsoft.com/<workspace>/<lakehouse>.Lakehouse/Files/dokime.",
                "",
            ),
            setting(
                TABLES_URL,
                "Power BI Tables",
                "OneLake URL of the landing zone of a mirrored database, such as https://onelake.dfs.fabric.microsoft.com/<workspace>/<database>.MountedRelationalDatabase/Files/LandingZone. Leave it empty to publish no tables.",
                "",
            ),
            setting(TENANT, "Tenant", "Microsoft Entra tenant ID or domain of the organization that owns the Fabric workspace.", ""),
            setting(CLIENT_ID, "App ID", "Application (client) ID of the Entra app registration Dokime signs in with.", ""),
            setting(
                AUTHORITY,
                "Sign-In Endpoint",
                "Microsoft Entra sign-in endpoint; change it only for a national cloud.",
                "https://login.microsoftonline.com",
            ),
        ],
        secrets: vec![
            secret(REFRESH_TOKEN, "Fabric Sign-In", "Saved by signing in to Microsoft Fabric with your own account."),
            secret(
                CLIENT_SECRET,
                "App Secret",
                "Client secret of the app registration, for an unattended lab machine instead of a personal sign-in.",
            ),
        ],
        store: Some(SyncStore {
            label: "Microsoft Fabric".into(),
            files: fabric.clone(),
            tables: Some(fabric),
        }),
        page: Some(Page {
            sections: vec![store, reporting, account],
        }),
        ..Plugin::of::<()>(env!("CARGO_PKG_VERSION"))
    })
}

/// The Frozen Catalog the Host Admits, Without Opening a Socket.
pub fn declarations() -> Result<Declarations> {
    plugin()?.declarations()
}

/* === Private Functions === */

/// The Entra App Testers Sign In Through.
async fn app(context: &Context) -> Result<App> {
    Ok(App {
        authority: text(context, AUTHORITY).await?,
        tenant: required(context, TENANT, "Enter the Entra Tenant").await?,
        client_id: required(context, CLIENT_ID, "Enter the App ID").await?,
    })
}

/// Sign In With the Lab Machine's App Secret When One Is Saved, Otherwise With the Tester's Own Sign-In.
async fn sign_in(context: &Context) -> Result<SignIn> {
    let saved = async |identifier| {
        context.secret(identifier).await.ok().and_then(|secret| String::from_utf8(secret).ok()).filter(|secret| !secret.trim().is_empty())
    };
    // The Sign-In Is Read Only Without an App Secret, So a Lab Machine Never Asks for a Secret It Lacks.
    let credential = match saved(CLIENT_SECRET).await {
        Some(secret) => Credential::ServicePrincipal { secret },
        None => match saved(REFRESH_TOKEN).await {
            Some(refresh_token) => Credential::Tester { refresh_token },
            None => return Err(Error::Invalid("Sign In to Microsoft Fabric: Sign In With Your Account or Save the App Secret".into())),
        },
    };
    Ok(SignIn {
        authority: text(context, AUTHORITY).await?,
        tenant: required(context, TENANT, "Enter the Entra Tenant").await?,
        client_id: required(context, CLIENT_ID, "Enter the App ID").await?,
        credential,
    })
}

async fn text(context: &Context, identifier: &str) -> Result<String> {
    match context.setting(identifier).await?.value {
        Some(setting_value::Value::Text(value)) => Ok(value.trim().to_owned()),
        _ => Err(Error::Invalid(format!("Configure Microsoft Fabric: Enter a Text Value for {identifier}"))),
    }
}

async fn required(context: &Context, identifier: &str, action: &str) -> Result<String> {
    let value = text(context, identifier).await?;
    if value.is_empty() {
        return Err(Error::Invalid(format!("Configure Microsoft Fabric: {action}")));
    }
    Ok(value)
}

fn setting(name: &str, title: &str, description: &str, default: &str) -> SettingDeclaration {
    SettingDeclaration {
        name: name.into(),
        title: title.into(),
        description: description.into(),
        default: Some(SettingValue {
            value: Some(setting_value::Value::Text(default.into())),
        }),
        ..Default::default()
    }
}

fn secret(identifier: &str, label: &str, description: &str) -> SecretDeclaration {
    SecretDeclaration {
        metadata: Some(Metadata {
            identifier: identifier.into(),
            label: label.into(),
            description: description.into(),
            ..Default::default()
        }),
        required: false,
        default: None,
    }
}

/* === Tests === */

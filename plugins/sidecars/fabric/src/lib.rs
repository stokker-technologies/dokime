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

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::Arc;

// Third Party Imports

// Local Imports
use dokime::operations::Context;
use dokime::plugin::Plugin;
use dokime::sync::{SyncFiles, SyncFuture, SyncPage, SyncStore};
use dokime::{Declarations, Error, Metadata, Result, SecretDeclaration, SettingDeclaration, SettingValue, setting_value};
use entra::{Credential, SignIn, Tokens};
use onelake::{Folder, Location};

/* === Constants === */

pub const IDENTIFIER: &str = "fabric";
pub const STORE_URL: &str = "store_url";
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
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Fabric {
    pub fn new() -> Result<Self> {
        // Every TLS Client in the Plugin Uses the Same Provider.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http =
            reqwest::Client::builder().build().map_err(|source| Error::Invalid(format!("Start the Microsoft Fabric Plugin: {source}")))?;
        Ok(Self { http, tokens: Tokens::default() })
    }

    async fn folder<T>(&self, context: &Context, call: impl AsyncFnOnce(&Folder<'_>) -> Result<T>) -> Result<T> {
        let location = Location::parse(&text(context, STORE_URL).await?)?;
        let sign_in = sign_in(context).await?;
        let folder = Folder {
            http: &self.http,
            tokens: &self.tokens,
            sign_in: &sign_in,
            location: &location,
        };
        call(&folder).await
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

/* === Public Functions === */

/// The Plugin: Its Settings, Its Sign-In Secrets and the Shared Store It Offers.
pub fn plugin() -> Result<Plugin> {
    Ok(Plugin {
        id: IDENTIFIER.into(),
        settings: vec![
            setting(
                STORE_URL,
                "Shared Store",
                "OneLake URL of the Lakehouse folder every tester syncs through, such as https://onelake.dfs.fabric.microsoft.com/<workspace>/<lakehouse>.Lakehouse/Files/dokime.",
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
            files: Arc::new(Fabric::new()?),
        }),
        ..Plugin::of::<()>(env!("CARGO_PKG_VERSION"))
    })
}

/// The Frozen Catalog the Host Admits, Without Opening a Socket.
pub fn declarations() -> Result<Declarations> {
    plugin()?.declarations()
}

/* === Private Functions === */

/// Sign In With the Lab Machine's App Secret When One Is Saved, Otherwise With the Tester's Own Sign-In.
async fn sign_in(context: &Context) -> Result<SignIn> {
    let saved = async |identifier| {
        context.secret(identifier).await.ok().and_then(|secret| String::from_utf8(secret).ok()).filter(|secret| !secret.trim().is_empty())
    };
    let credential = match (saved(CLIENT_SECRET).await, saved(REFRESH_TOKEN).await) {
        (Some(secret), _) => Credential::ServicePrincipal { secret },
        (None, Some(refresh_token)) => Credential::Tester { refresh_token },
        (None, None) => return Err(Error::Invalid("Sign In to Microsoft Fabric: Sign In With Your Account or Save the App Secret".into())),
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

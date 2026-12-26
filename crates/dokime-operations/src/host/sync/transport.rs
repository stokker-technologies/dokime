/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sync Transport

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::io::{self, Read, Seek, SeekFrom};

// Third Party Imports
use harmos_protocol::host::PluginState;
use prost::Message;

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::backend::SyncStore;
use dokime_protocol::model::SyncTransport;
use dokime_protocol::plugin::{
    SyncDeleteRequest, SyncDeleteResponse, SyncFile, SyncListRequest, SyncListResponse, SyncPublishRequest, SyncPublishResponse,
    SyncReadRequest, SyncReadResponse, SyncRenameRequest, SyncRenameResponse, SyncWriteRequest, SyncWriteResponse,
};

/* === Constants === */

/// The Catalog Section a Plugin Declares Its Shared Store In.
pub const SECTION: &str = "dokime.model.v1.SyncTransport";

/// The Most Bytes One Transport Call Carries, Below the Host's Message Bound.
const CHUNK_BYTES: usize = 4 << 20;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Shared Store a Ready Plugin Offers, Reached Through Its Declared Operations.
#[derive(Clone)]
pub struct Transport {
    context: Context,
    actions: SyncTransport,
}

/// A File in the Shared Store, Read in Blocks and Seekable, So an Archive Imports Straight From It.
pub struct RemoteReader {
    transport: Transport,
    path: String,
    length: u64,
    position: u64,
    block: Vec<u8>,
    block_start: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Transport {
    /// The Shared Store `plugin` Declares, Once the Plugin Is Ready.
    pub async fn select(context: &Context, plugin: &str) -> Result<Self> {
        let plugins = context.host.plugins().await?;
        let entry = plugins
            .iter()
            .find(|entry| entry.name == plugin && entry.state == PluginState::Ready as i32)
            .ok_or_else(|| Error::Precondition("Sync: Wait for the Selected Plugin to Become Ready".into()))?;
        let section = entry
            .description
            .as_ref()
            .and_then(|description| description.declarations.as_ref())
            .and_then(|catalog| catalog.sections.iter().find(|section| section.r#type == SECTION))
            .ok_or_else(|| Error::Precondition("Sync: Select a Plugin That Offers a Shared Store".into()))?;
        Ok(Self {
            context: context.clone(),
            actions: SyncTransport::decode(section.payload.as_slice())?,
        })
    }

    /// The Most Bytes One Call Carries.
    pub fn chunk(&self) -> usize {
        CHUNK_BYTES.min(self.context.settings.message_bytes.saturating_sub(64 * 1024)).max(64 * 1024)
    }

    pub async fn write(&self, path: &str, offset: u64, data: Vec<u8>, finish: bool) -> Result<()> {
        let request = SyncWriteRequest { path: path.into(), offset, data, finish };
        self.call::<_, SyncWriteResponse>(&self.actions.write, request).await.map(|_| ())
    }

    /// Whether the Store Publishes Reporting Tables.
    pub fn publishes(&self) -> bool {
        !self.actions.publish.is_empty()
    }

    /// Publish Rows of One Table; False When the Store Keeps No Tables Now.
    pub async fn publish(&self, table: &str, keys: Vec<String>, data: Vec<u8>, name: &str) -> Result<bool> {
        let request = SyncPublishRequest {
            table: table.into(),
            keys,
            data,
            name: name.into(),
        };
        self.call::<_, SyncPublishResponse>(&self.actions.publish, request).await.map(|response| !response.off)
    }

    pub async fn read(&self, path: &str, offset: u64, max_bytes: u32) -> Result<Vec<u8>> {
        let request = SyncReadRequest { path: path.into(), offset, max_bytes };
        Ok(self.call::<_, SyncReadResponse>(&self.actions.read, request).await?.data)
    }

    /// Every Visible File Under `prefix`, Across All Pages.
    pub async fn list(&self, prefix: &str) -> Result<Vec<SyncFile>> {
        let mut files = Vec::new();
        let mut page_token = String::new();
        loop {
            let request = SyncListRequest { prefix: prefix.into(), page_token };
            let page = self.call::<_, SyncListResponse>(&self.actions.list, request).await?;
            files.extend(page.files);
            if page.next_page_token.is_empty() {
                return Ok(files);
            }
            page_token = page.next_page_token;
        }
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let request = SyncRenameRequest { from: from.into(), to: to.into() };
        self.call::<_, SyncRenameResponse>(&self.actions.rename, request).await.map(|_| ())
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        self.call::<_, SyncDeleteResponse>(&self.actions.delete, SyncDeleteRequest { path: path.into() }).await.map(|_| ())
    }

    async fn call<Q: Message, R: Message + Default>(&self, action: &str, request: Q) -> Result<R> {
        let payload = self.context.operations.call_encoded(action, request.encode_to_vec()).await.map_err(|source| Error::Native {
            action: "Sync Through the Shared Store",
            source,
        })?;
        Ok(R::decode(payload.as_slice())?)
    }
}

impl RemoteReader {
    pub fn new(transport: Transport, path: String, length: u64) -> Self {
        Self {
            transport,
            path,
            length,
            position: 0,
            block: Vec::new(),
            block_start: 0,
        }
    }
}

impl Read for RemoteReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() || self.position >= self.length {
            return Ok(0);
        }
        let block_end = self.block_start + self.block.len() as u64;
        if self.position < self.block_start || self.position >= block_end {
            let wanted = (self.length - self.position).min(self.transport.chunk() as u64) as u32;
            let read = self.transport.read(&self.path, self.position, wanted);
            self.block = crate::host::block(read).and_then(|read| read).map_err(io::Error::other)?;
            self.block_start = self.position;
            if self.block.is_empty() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, format!("Sync: {} Ended Before Its Listed Length", self.path)));
            }
        }
        let start = (self.position - self.block_start) as usize;
        let copied = buffer.len().min(self.block.len() - start);
        buffer[..copied].copy_from_slice(&self.block[start..start + copied]);
        self.position += copied as u64;
        Ok(copied)
    }
}

impl Seek for RemoteReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => self.length.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        self.position = position.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Sync: Seek Within the File"))?;
        Ok(self.position)
    }
}

/* === Public Functions === */

/// The Shared Stores Ready Plugins Offer, Each Under Its Declared Label.
pub async fn stores(context: &Context) -> Result<Vec<SyncStore>> {
    let mut stores = Vec::new();
    for entry in context.host.plugins().await?.iter().filter(|entry| entry.state == PluginState::Ready as i32) {
        let sections =
            entry.description.as_ref().and_then(|description| description.declarations.as_ref()).map(|catalog| &catalog.sections);
        for section in sections.into_iter().flatten().filter(|section| section.r#type == SECTION) {
            let declared = SyncTransport::decode(section.payload.as_slice())?;
            stores.push(SyncStore {
                plugin: entry.name.clone(),
                label: declared.metadata.map(|metadata| metadata.label).unwrap_or_default(),
            });
        }
    }
    Ok(stores)
}

/* === Private Functions === */

/* === Tests === */

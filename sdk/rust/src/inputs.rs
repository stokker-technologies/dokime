/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Parameter Defaults and Verified Execution Copies

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

// Third Party Imports
use ::harmos::{Visibility, plugin};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

// Local Imports
use crate::message::Wire;
use crate::wire::model::{FileValue, Suite, Value, ValueType, parameter_expression, value};
use crate::wire::plugin::{FilesReadRequest, FilesReadResponse};
use crate::{Context, Error, ParameterType, Result, authoring, operation};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A file parameter. Its verified local copy is available in execution handlers.
#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    pub digest: String,
    path: Option<PathBuf>,
    value: FileValue,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl File {
    /// A file packaged with the plugin, as in `default = "assets/project.xml"`.
    #[doc(hidden)]
    pub fn asset(path: &str) -> Self {
        // The Digest and Size Follow When the Plugin Publishes Its Suites.
        Self::from(FileValue { name: path.into(), ..Default::default() })
    }

    pub fn path(&self) -> Result<&Path> {
        self.path.as_deref().ok_or_else(|| Error::Invalid("Read Input: Open Its Path in an Execution Handler After Materialization".into()))
    }
}

/// A file already stored on the host, to give a case.
impl From<FileValue> for File {
    fn from(value: FileValue) -> Self {
        Self {
            name: value.name.clone(),
            digest: hex(&value.sha256),
            path: None,
            value,
        }
    }
}

impl ParameterType for File {
    const TYPE: ValueType = ValueType::File;

    fn read(value: Option<&Value>) -> Result<Self> {
        let Some(value::Kind::File(input)) = value.and_then(|value| value.kind.as_ref()) else {
            return Err(Error::Invalid("Supply a File".into()));
        };
        let mut file = Self::from(input.clone());
        file.path = Some(cache(&file)?);
        Ok(file)
    }
    fn write(self) -> Value {
        Value {
            kind: Some(value::Kind::File(self.value)),
        }
    }
}

/* === Public Functions === */

pub(crate) fn register(inner: plugin::Plugin, identifier: &str, suites: &mut [Suite]) -> Result<plugin::Plugin> {
    let mut assets = HashMap::new();
    for parameter in suites.iter_mut().flat_map(|s| &mut s.templates).flat_map(|t| &mut t.parameters) {
        if parameter.r#type != ValueType::File as i32 {
            continue;
        }
        let Some(expression) = &mut parameter.expression else { continue };
        let id = &parameter.metadata.as_ref().expect("Named Parameter").identifier;
        let Some(parameter_expression::Kind::Literal(Value { kind: Some(value::Kind::File(input)) })) = &mut expression.kind else {
            return Err(Error::Invalid(format!("Declare File Parameter {id}: Use a Literal Asset")));
        };
        let (path, value) = asset(&input.name).map_err(|source| {
            Error::Invalid(format!("Declare File Parameter {id}: Supply an Existing File Under assets/ at {}: {source}", input.name))
        })?;
        assets.insert(value.sha256.clone(), path);
        *input = value;
    }
    if assets.is_empty() {
        return Ok(inner);
    }
    let contribution = crate::wire::model::FilesContribution {
        read: authoring::plugin_member(identifier, "inputs.read"),
    };
    let read = operation::wire(
        contribution.read.clone(),
        Visibility::Protected,
        async move |_: &plugin::Context, Wire(request): Wire<FilesReadRequest>| {
            let path = assets.get(&request.sha256).ok_or_else(|| Error::Invalid("Read Default: Select a Declared Asset Digest".into()))?;
            let mut file = tokio::fs::File::open(path).await.map_err(invalid)?;
            file.seek(io::SeekFrom::Start(request.offset)).await.map_err(invalid)?;
            let mut data = Vec::new();
            file.take(request.max_bytes.min(1024 * 1024)).read_to_end(&mut data).await.map_err(invalid)?;
            Ok(Wire(FilesReadResponse { data }))
        },
    );
    inner.register(|r| r.register(read))?.register(|r| r.register(plugin::Contribution(Wire(contribution))))
}

pub(crate) async fn prepare(context: &Context) -> Result<()> {
    for value in context.test_case()?.parameters.values() {
        let Some(value::Kind::File(input)) = &value.kind else { continue };
        let path = cache(&File::from(input.clone()))?;
        let reference = input
            .file
            .as_ref()
            .filter(|f| f.sha256 == input.sha256 && f.length == input.size_bytes)
            .ok_or_else(|| Error::Invalid("Read Input: Restore Its Published File".into()))?;
        let folder = path.parent().unwrap();
        tokio::fs::create_dir_all(folder).await.map_err(invalid)?;
        if verified(&path, input).await? {
            continue;
        }
        let temporary = folder.join(Uuid::now_v7().to_string());
        let result = async {
            let mut output = tokio::fs::File::create_new(&temporary).await.map_err(invalid)?;
            let mut hash = Sha256::new();
            let mut offset = 0;
            while offset < input.size_bytes {
                let data = context.host().files.read(reference.clone(), offset, 0).await?.data;
                if data.is_empty() || data.len() as u64 > input.size_bytes - offset {
                    return Err(Error::Invalid(format!("Read Input: Restore the Complete Bytes of {}", input.name)));
                }
                hash.update(&data);
                output.write_all(&data).await.map_err(invalid)?;
                offset += data.len() as u64;
            }
            output.flush().await.map_err(invalid)?;
            drop(output);
            if hash.finalize()[..] != input.sha256 {
                return Err(Error::Invalid(format!("Read Input: Restore the SHA-256 Digest of {}", input.name)));
            }
            protect(&temporary).map_err(invalid)?;
            if let Err(error) = fs::rename(&temporary, &path)
                && !verified(&path, input).await?
            {
                #[cfg(windows)]
                if error.kind() == io::ErrorKind::PermissionDenied && path.is_file() {
                    writable(&path).map_err(invalid)?;
                    fs::rename(&temporary, &path).map_err(invalid)?;
                    return Ok(());
                }
                return Err(invalid(error));
            }
            Ok(())
        }
        .await;
        if temporary.exists() {
            #[cfg(windows)]
            let _ = writable(&temporary);
            let _ = fs::remove_file(&temporary);
        }
        result?;
    }
    Ok(())
}

/* === Private Functions === */

fn asset(default: &str) -> io::Result<(PathBuf, FileValue)> {
    let bad = || io::Error::other("Use a Relative Forward-Slash Asset Path");
    if !default.starts_with("assets/") || default.contains(['\\', ':']) || default.split('/').any(|s| s == "..") {
        return Err(bad());
    }
    let root = env::var_os("DOKIME_PLUGIN_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            env::current_exe()
                .ok()?
                .ancestors()
                .find(|p| p.join("dokime.json").is_file() || p.join("dokime.toml").is_file())
                .map(Path::to_owned)
        })
        .ok_or_else(bad)?
        .canonicalize()?;
    let assets = root.join("assets").canonicalize()?;
    let path = root.join(default).canonicalize()?;
    checked_asset(&root, &assets, path)
}

fn checked_asset(root: &Path, assets: &Path, path: PathBuf) -> io::Result<(PathBuf, FileValue)> {
    let bad = || io::Error::other("Use a File Under assets/");
    if assets == root || !assets.starts_with(root) || !path.starts_with(assets) || !path.is_file() {
        return Err(bad());
    }
    let value = FileValue {
        name: path.file_name().and_then(|name| name.to_str()).ok_or_else(bad)?.into(),
        media_type: media_type(&path).into(),
        sha256: digest(&path)?,
        size_bytes: path.metadata()?.len(),
        ..Default::default()
    };
    Ok((path, value))
}

fn media_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("xml") => "application/xml",
        Some("json") => "application/json",
        Some("txt") => "text/plain",
        Some("csv") => "text/csv",
        _ => "application/octet-stream",
    }
}

fn cache(file: &File) -> Result<PathBuf> {
    if file.digest.len() != 64
        || file.name.trim().is_empty()
        || matches!(file.name.as_str(), "." | "..")
        || file.name.contains(['/', '\\', ':', '\0'])
    {
        return Err(Error::Invalid("Read Input: Supply a Digest and a File Name Without Folders".into()));
    }
    let root = env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CACHE_HOME" })
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".cache")))
        .ok_or_else(|| Error::Invalid("Read Input: Configure a User Cache".into()))?;
    Ok(root.join("dokime/inputs").join(&file.digest).join(&file.name))
}

async fn verified(path: &Path, input: &FileValue) -> Result<bool> {
    let path = path.to_owned();
    let expected = input.sha256.clone();
    tokio::task::spawn_blocking(move || {
        if !path.is_file() || digest(&path).map_err(invalid)? != expected {
            return Ok(false);
        }
        protect(&path).map_err(invalid)?;
        Ok(true)
    })
    .await
    .map_err(invalid)?
}

#[cfg(windows)]
#[expect(clippy::permissions_set_readonly_false, reason = "compiled only on Windows, where it clears the read-only attribute")]
fn writable(path: &Path) -> io::Result<()> {
    let mut permissions = path.metadata()?.permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

fn protect(path: &Path) -> io::Result<()> {
    let mut permissions = path.metadata()?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)
}

fn digest(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut bytes = [0; 16384];
    loop {
        let count = file.read(&mut bytes)?;
        if count == 0 {
            return Ok(digest.finalize().to_vec());
        }
        digest.update(&bytes[..count]);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Read Input File: {error}"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use crate::templates::{File, Template, TemplateParameters};
    use crate::{Parameters, Plugin, Suite};

    #[derive(dokime::Parameters)]
    struct Project {
        #[dokime(label = "Project File", default = "assets/../secret.xml", media_types = ["application/xml"])]
        project: File,
        #[dokime(label = "Overlay")]
        overlay: Option<File>,
    }

    #[test]
    fn file_parameters_require_a_distinct_assets_folder() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = root.join("src/inputs.rs");
        assert!(super::checked_asset(root, root, source).is_err());
        let declared = Project::declare();
        assert!(declared[0].required && !declared[1].required);
        assert_eq!(declared[0].media_types, ["application/xml"]);
        assert_eq!(super::media_type(std::path::Path::new("project.XML")), "application/xml");
    }

    #[test]
    fn file_parameters_reject_traversal_at_description() {
        let template = Template {
            parameters: TemplateParameters::of::<Project>(),
            ..Template::of::<Project>()
        };
        let suite = Suite {
            templates: vec![template],
            ..Suite::of::<Project>()
        };
        let plugin = Plugin {
            suites: vec![suite],
            ..Plugin::of::<Project>("1.0.0")
        };
        let error = plugin.declarations().unwrap_err().to_string();
        assert!(error.contains("project") && error.contains("assets/../secret.xml"), "{error}");
    }
}

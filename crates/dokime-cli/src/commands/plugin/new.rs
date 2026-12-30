/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Create an SDK Starter

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env, fs,
    path::{self, Path, PathBuf},
    time::Duration,
};

// Third Party Imports
use reqwest::Client;
use serde_json::Value;
use toml_edit::DocumentMut;

// Local Imports
use crate::{Result, settings::Settings};

/* === Constants === */

include!(concat!(env!("OUT_DIR"), "/examples.rs"));

const DOKIME_TOOL: &str = "github:stokker-technologies/dokime";

/// The dokime.toml Schema Each Release Attaches, Pinned to the Release That Created the Project.
const SCHEMA: &str =
    concat!("https://github.com/stokker-technologies/dokime/releases/download/v", env!("CARGO_PKG_VERSION"), "/dokime.schema.json");

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
#[command(about = "Create an SDK Project")]
pub(crate) struct Args {
    #[arg(default_value = ".", help = "Project Folder, New or Without Starter Files; Its Name Becomes the Project Name")]
    path: PathBuf,

    #[arg(long, value_enum, default_value = "python", help = "SDK Language")]
    lang: Language,

    #[arg(long, help = "Use Starter Sources and the Local SDK From This Checkout (DOKIME_NEW_FROM)")]
    from: Option<PathBuf>,

    #[arg(long, requires = "sdk_sha256", help = "C++ Installed SDK Archive URL or Local Path")]
    sdk_url: Option<String>,

    #[arg(long, requires = "sdk_url", help = "C++ SDK Source Archive SHA-256")]
    sdk_sha256: Option<String>,
}

/* === Enums === */

#[derive(Clone, Copy, clap::ValueEnum)]
enum Language {
    Rust,
    Python,
    Csharp,
    Cpp,
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, settings: Settings) -> Result<()> {
    let checkout = source_checkout(args.from, env::var_os("DOKIME_NEW_FROM").map(PathBuf::from))?;
    let embedded = match args.lang {
        Language::Rust => RUST,
        Language::Python => PYTHON,
        Language::Csharp => CSHARP,
        Language::Cpp => CPP,
    };
    let files = starter_files(args.lang, embedded, checkout.as_deref())?;
    // Name the Project After Its Folder, Also When That Folder Is the Current One.
    let folder = if args.path.is_dir() { args.path.canonicalize()? } else { path::absolute(&args.path)? };
    if matches!(args.lang, Language::Csharp) {
        return write_project(&args.path, csharp_files(&folder, files, checkout.as_deref())?);
    }
    let names = if matches!(args.lang, Language::Python | Language::Rust | Language::Cpp) {
        Some(project_names(&folder, args.lang)?)
    } else {
        None
    };
    let mut presets = None;
    if matches!(args.lang, Language::Cpp) && checkout.is_none() {
        let (url, digest) = match args.sdk_url.zip(args.sdk_sha256) {
            Some(coordinates) => coordinates,
            None => released_sdk(Duration::from_secs(settings.read_timeout_s)).await?,
        };
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Create C++ Project: Supply the Published 64-Digit SHA-256".into());
        }
        presets = Some((url, digest));
    }
    let mut outputs = Vec::with_capacity(files.len());
    for (relative, bytes) in files {
        let relative = match &names {
            Some((_, package)) => relative.replace("starter_project", package),
            None => relative,
        };
        let bytes = if relative == "CMakePresets.json" && checkout.is_none() {
            let (url, digest) = presets.as_ref().ok_or("Create C++ Project: Missing SDK Coordinates")?;
            let mut value: Value = serde_json::from_slice(&bytes)?;
            value["configurePresets"][0]["cacheVariables"]["DOKIME_SDK_URL"] = url.clone().into();
            value["configurePresets"][0]["cacheVariables"]["DOKIME_SDK_SHA256"] = digest.clone().into();
            serde_json::to_vec_pretty(&value)?
        } else {
            match (str::from_utf8(&bytes), &names) {
                (Ok(text), Some((name, package))) => {
                    let text = text
                        .replace("starter_project", package)
                        .replace("starter-project", name)
                        .replace("Starter Project", &project_title(name));
                    local_dependency(args.lang, &relative, text, checkout.as_deref())?.into_bytes()
                }
                (Ok(text), None) => local_dependency(args.lang, &relative, text.into(), checkout.as_deref())?.into_bytes(),
                (Err(_), _) => bytes,
            }
        };
        outputs.push((relative, bytes));
    }
    write_project(&args.path, outputs)
}

/* === Private Functions === */

/// The C++ SDK this release attaches for the native target and its line in the release's checksums.
async fn released_sdk(timeout: Duration) -> Result<(String, String)> {
    if cfg!(target_os = "macos") {
        return Err("Create C++ Project: No C++ SDK Is Published for macOS; Pass --sdk-url or Use a Dokime Checkout".into());
    }
    let (target, format) = if cfg!(windows) { ("x86_64-pc-windows-msvc", "zip") } else { ("x86_64-unknown-linux-gnu", "tar.gz") };
    let name = format!("dokime-cpp-{}-{target}.{format}", env!("CARGO_PKG_VERSION"));
    let release = concat!("https://github.com/stokker-technologies/dokime/releases/download/v", env!("CARGO_PKG_VERSION"));
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let client = Client::builder().timeout(timeout).build()?;
    let checksums = client.get(format!("{release}/SHA256SUMS")).send().await?.error_for_status()?.text().await?;
    let digest = listed(&checksums, &name).ok_or_else(|| format!("Create C++ Project: The Release Lists No {name}"))?;
    Ok((format!("{release}/{name}"), digest.into()))
}

fn listed<'a>(checksums: &'a str, name: &str) -> Option<&'a str> {
    checksums.lines().filter_map(|line| line.split_once("  ")).find_map(|(digest, file)| (file == name).then_some(digest))
}

fn source_checkout(argument: Option<PathBuf>, environment: Option<PathBuf>) -> Result<Option<PathBuf>> {
    argument
        .or(environment)
        .map(|path| -> Result<PathBuf> {
            let path = path
                .canonicalize()
                .map_err(|error| format!("Create Project: Choose a Readable SDK Checkout {}: {error}", path.display()))?;
            let text = path.to_string_lossy();
            // Native Build Tools Normalize Relative Project References After This Boundary.
            let path = if let Some(server) = text.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{server}"))
            } else if let Some(local) = text.strip_prefix(r"\\?\") {
                PathBuf::from(local)
            } else {
                path
            };
            Ok(path)
        })
        .transpose()
}

fn starter_files(language: Language, embedded: &[(&str, &[u8])], checkout: Option<&Path>) -> Result<Vec<(String, Vec<u8>)>> {
    let Some(checkout) = checkout else {
        return Ok(embedded.iter().map(|(path, bytes)| ((*path).into(), bytes.to_vec())).collect());
    };
    let folder = match language {
        Language::Rust => "sdk/rust/examples/starter",
        Language::Python => "sdk/python/examples/starter",
        Language::Csharp => "sdk/csharp/examples/Starter",
        Language::Cpp => "sdk/cpp/examples/starter",
    };
    read_starter(&checkout.join(folder), language)
}

fn read_starter(root: &Path, language: Language) -> Result<Vec<(String, Vec<u8>)>> {
    if !root.is_dir() {
        return Err(format!("Create Project: Starter Is Missing at {}; Choose a Checkout Containing That Starter", root.display()).into());
    }
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(name.as_ref(), "target" | "build" | ".git" | ".venv" | "__pycache__" | "_input" | "_output" | "credentials")
                || (matches!(language, Language::Csharp) && matches!(name.as_ref(), "bin" | "obj"))
                || name == ".env"
                || (name.starts_with(".env.") && name != ".env.example")
                || matches!(name.as_ref(), "uv.lock" | "Cargo.lock" | "packages.lock.json")
                || matches!(name.as_ref(), "credentials.json" | ".netrc" | ".pypirc" | "id_rsa" | "id_ed25519")
                || [".key", ".pem", ".pair", ".dokime", ".pyc"].iter().any(|suffix| name.ends_with(suffix))
            {
                continue;
            }
            let path = entry.path();
            let relative = path.strip_prefix(root).expect("Starter File Remains Below Its Root").to_string_lossy().replace('\\', "/");
            if relative.starts_with("assets/plugin/") {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(format!("Create Project: Replace Starter Symlink {} With a Regular File", path.display()).into());
            }
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                files.push((relative, fs::read(path)?));
            }
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

fn local_dependency(language: Language, relative: &str, text: String, checkout: Option<&Path>) -> Result<String> {
    // The Repository Starter Resolves Its Own Checkout; Created Projects Require the Published SDK.
    let text = match (language, text.split_once("\n[tool.uv.sources]")) {
        (Language::Python, Some((head, rest))) if relative == "pyproject.toml" => {
            format!("{}\n{}", head.trim_end(), rest.find("\n[").map_or("", |end| &rest[end..]))
        }
        _ => text,
    };
    let Some(checkout) = checkout else {
        // Created Projects Pin the Command-Line Tool That Created Them.
        if relative == "mise.toml" || relative.ends_with("/mise.toml") {
            return Ok(text.replace(
                "[tools.\"github:stokker-technologies/dokime\"]\nversion = \"latest\"",
                &format!("[tools.\"github:stokker-technologies/dokime\"]\nversion = \"{}\"", env!("CARGO_PKG_VERSION")),
            ));
        }
        return Ok(text);
    };
    let directory = checkout.join("sdk").join(match language {
        Language::Rust => "rust",
        Language::Python => "python",
        Language::Csharp => "csharp",
        Language::Cpp => "cpp",
    });
    let path = directory.to_string_lossy().replace('\\', "/");
    let literal = serde_json::to_string(&path)?;
    if relative == "mise.toml" || relative.ends_with("/mise.toml") {
        let mut configuration: toml::Value = toml::from_str(&text)?;
        if let Some(tools) = configuration.get_mut("tools").and_then(toml::Value::as_table_mut) {
            tools.remove(DOKIME_TOOL);
        }
        return toml::to_string_pretty(&configuration)
            .map_err(|error| format!("Create Project: Write the Checkout Tool Configuration: {error}").into());
    }
    match language {
        Language::Python if relative == "pyproject.toml" => Ok(format!("{text}\n[tool.uv.sources]\ndokime-sdk = {{ path = {literal} }}\n")),
        Language::Rust if relative == "Cargo.toml" => {
            let mut manifest: toml::Value = toml::from_str(&text)?;
            let dependencies = manifest
                .get_mut("dependencies")
                .and_then(toml::Value::as_table_mut)
                .ok_or("Create Rust Project: Declare dependencies.dokime in the Starter Cargo.toml")?;
            dependencies
                .insert("dokime".into(), toml::Value::Table(toml::map::Map::from_iter([("path".into(), toml::Value::String(path))])));
            Ok(toml::to_string_pretty(&manifest)
                .map_err(|error| format!("Create Rust Project: Write the Local SDK Dependency: {error}"))?)
        }
        Language::Csharp if relative.ends_with(".csproj") => {
            let local = format!("{path}/src/Dokime/Dokime.csproj").replace('&', "&amp;").replace('"', "&quot;");
            Ok(text
                .lines()
                .map(|line| {
                    if line.contains("<PackageReference Include=\"Dokime\"") {
                        format!("    <ProjectReference Include=\"{local}\" />\n")
                    } else {
                        format!("{line}\n")
                    }
                })
                .collect())
        }
        Language::Cpp if relative.ends_with("CMakeLists.txt") => {
            let start = text.find("if(DOKIME_SDK_URL)").ok_or("Create C++ Project: Declare the SDK Source Selection in CMakeLists.txt")?;
            let end = text.find("find_package(Dokime CONFIG REQUIRED)").ok_or("Create C++ Project: Declare the Dokime CMake Dependency")?
                + "find_package(Dokime CONFIG REQUIRED)".len();
            Ok(format!("{}add_subdirectory({literal} \"${{CMAKE_BINARY_DIR}}/dokime-sdk\"){}", &text[..start], &text[end..]))
        }
        _ => Ok(text),
    }
}

fn csharp_files(directory: &Path, files: Vec<(String, Vec<u8>)>, checkout: Option<&Path>) -> Result<Vec<(String, Vec<u8>)>> {
    let name = directory.file_name().and_then(|value| value.to_str()).ok_or("Create C# Project: Choose a UTF-8 Folder Name")?;
    let words = name.split(|character: char| !character.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>();
    let namespace = words
        .iter()
        .map(|word| {
            let mut characters = word.chars();
            let first = characters.next().expect("A project word is nonempty").to_ascii_uppercase();
            format!("{first}{}", characters.as_str())
        })
        .collect::<String>();
    if !namespace.starts_with(|character: char| character.is_ascii_alphabetic()) || namespace == "Dokime" || namespace == "System" {
        return Err("Create C# Project: Choose a Name Beginning with a Letter That Does Not Shadow Dokime or System".into());
    }
    // The Plugin Identifier Is the Project Name in Lowercase Words Joined by `_`, Like the Other Starters.
    let identifier = words.join("_").to_ascii_lowercase();
    files
        .into_iter()
        .map(|(relative, bytes)| {
            let relative = relative.replace("Example", &namespace);
            let bytes = match str::from_utf8(&bytes) {
                Ok(text) => local_dependency(
                    Language::Csharp,
                    &relative,
                    text.replace("Example", &namespace)
                        .replace("starter_project", &identifier)
                        .replace("Starter Project", &project_title(name)),
                    checkout,
                )?
                .into_bytes(),
                Err(_) => bytes,
            };
            Ok((relative, bytes))
        })
        .collect()
}

fn write_project(directory: &Path, mut outputs: Vec<(String, Vec<u8>)>) -> Result<()> {
    // Editors That Read Taplo Directives Complete and Check dokime.toml Against This Release's Schema.
    if let Some((_, bytes)) = outputs.iter_mut().find(|(relative, _)| relative == "dokime.toml") {
        bytes.splice(0..0, format!("#:schema {SCHEMA}\n").into_bytes());
    }
    // A Folder That Already Exists Keeps Every File; Only Its mise.toml Gains the Starter's Missing Tools and Tasks.
    let existed = directory.exists();
    let tools = directory.join("mise.toml");
    let original = if tools.is_file() { Some(fs::read_to_string(&tools)?) } else { None };
    if existed {
        let conflicts = outputs
            .iter()
            .map(|(relative, _)| relative.as_str())
            .filter(|relative| *relative != "mise.toml" && directory.join(relative).exists())
            .collect::<Vec<_>>();
        if let Some(first) = conflicts.first() {
            let more = if conflicts.len() > 1 { format!(" and {} More Starter Files", conflicts.len() - 1) } else { String::new() };
            return Err(
                format!("{} Already Holds {first}{more}; Choose an Empty Folder or One With Only mise.toml", directory.display()).into()
            );
        }
        if let Some(original) = &original
            && let Some((_, bytes)) = outputs.iter_mut().find(|(relative, _)| relative == "mise.toml")
        {
            *bytes = merge_tools(original, str::from_utf8(bytes)?)?.into_bytes();
        }
    }
    fs::create_dir_all(directory)?;
    let mut written = Vec::with_capacity(outputs.len());
    let result = outputs.iter().try_for_each(|(relative, bytes)| -> Result<()> {
        let destination = directory.join(relative);
        fs::create_dir_all(destination.parent().expect("A Starter File Has a Project Folder"))?;
        fs::write(&destination, bytes)?;
        written.push(destination);
        Ok(())
    });
    if let Err(error) = result {
        if existed {
            for path in written {
                fs::remove_file(path)?;
            }
            if let Some(original) = original {
                fs::write(tools, original)?;
            }
        } else {
            fs::remove_dir_all(directory)?;
        }
        return Err(error);
    }
    crate::output::line(format!("Created {}", path::absolute(directory)?.display()))?;
    Ok(())
}

fn merge_tools(existing: &str, starter: &str) -> Result<String> {
    let mut document = existing.parse::<DocumentMut>().map_err(|error| format!("Create Project: Read the Existing mise.toml: {error}"))?;
    let starter = starter.parse::<DocumentMut>().map_err(|error| format!("Create Project: Read the Starter mise.toml: {error}"))?;
    for (key, item) in starter.iter() {
        let Some(current) = document.get_mut(key) else {
            document.insert(key, item.clone());
            continue;
        };
        let (Some(current), Some(added)) = (current.as_table_like_mut(), item.as_table_like()) else {
            continue;
        };
        // The Folder's Own Pin of the Dokime Command, in Any Option Spelling, Wins Over the Starter's.
        let pinned = key == "tools" && current.iter().any(|(tool, _)| tool.starts_with(DOKIME_TOOL));
        for (name, value) in added.iter() {
            if current.get(name).is_none() && !(pinned && name.starts_with(DOKIME_TOOL)) {
                current.insert(name, value.clone());
            }
        }
    }
    Ok(document.to_string())
}

fn project_title(name: &str) -> String {
    let words = name.split(|character: char| !character.is_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>();
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            let word = word.to_lowercase();
            if index != 0
                && index + 1 != words.len()
                && matches!(
                    word.as_str(),
                    "a" | "an"
                        | "the"
                        | "and"
                        | "but"
                        | "or"
                        | "nor"
                        | "for"
                        | "so"
                        | "yet"
                        | "as"
                        | "at"
                        | "by"
                        | "in"
                        | "of"
                        | "on"
                        | "per"
                        | "to"
                        | "up"
                        | "via"
                )
            {
                return word;
            }
            let mut characters = word.chars();
            match characters.next() {
                Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
                None => word,
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn project_names(path: &Path, language: Language) -> Result<(String, String)> {
    let label = match language {
        Language::Rust => "Rust",
        Language::Python => "Python",
        Language::Csharp => "C#",
        Language::Cpp => "C++",
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("Create {label} Project: Choose a UTF-8 Project Folder Name"))?;
    if matches!(language, Language::Rust) && !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) {
        return Err("Create Rust Project: Choose an ASCII Package Name Containing Only Letters, Digits, Hyphens and Underscores".into());
    }
    let package = name
        .chars()
        .flat_map(char::to_lowercase)
        .map(|character| if character.is_ascii_alphanumeric() { character } else { '_' })
        .collect::<String>();
    if !package.bytes().any(|byte| byte.is_ascii_alphanumeric()) {
        return Err(format!("Create {label} Project: Choose a Name With at Least One ASCII Letter").into());
    }
    // The Package Also Names the Plugin, Whose Identifier Starts With a Letter.
    if !package.starts_with(|character: char| character.is_ascii_lowercase()) {
        return Err(format!("Create {label} Project: Start the Name With a Letter").into());
    }
    let keyword = if matches!(language, Language::Rust) {
        matches!(
            package.as_str(),
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
                | "abstract"
                | "become"
                | "box"
                | "do"
                | "final"
                | "gen"
                | "macro"
                | "override"
                | "priv"
                | "try"
                | "typeof"
                | "unsized"
                | "virtual"
                | "yield"
        )
    } else if matches!(language, Language::Cpp) {
        matches!(
            package.as_str(),
            "alignas"
                | "alignof"
                | "and"
                | "and_eq"
                | "asm"
                | "auto"
                | "bitand"
                | "bitor"
                | "bool"
                | "break"
                | "case"
                | "catch"
                | "char"
                | "char8_t"
                | "char16_t"
                | "char32_t"
                | "class"
                | "compl"
                | "concept"
                | "const"
                | "consteval"
                | "constexpr"
                | "constinit"
                | "const_cast"
                | "continue"
                | "co_await"
                | "co_return"
                | "co_yield"
                | "decltype"
                | "default"
                | "delete"
                | "do"
                | "double"
                | "dynamic_cast"
                | "else"
                | "enum"
                | "explicit"
                | "export"
                | "extern"
                | "false"
                | "float"
                | "for"
                | "friend"
                | "goto"
                | "if"
                | "inline"
                | "int"
                | "long"
                | "mutable"
                | "namespace"
                | "new"
                | "noexcept"
                | "not"
                | "not_eq"
                | "nullptr"
                | "operator"
                | "or"
                | "or_eq"
                | "private"
                | "protected"
                | "public"
                | "register"
                | "reinterpret_cast"
                | "requires"
                | "return"
                | "short"
                | "signed"
                | "sizeof"
                | "static"
                | "static_assert"
                | "static_cast"
                | "struct"
                | "switch"
                | "template"
                | "this"
                | "thread_local"
                | "throw"
                | "true"
                | "try"
                | "typedef"
                | "typeid"
                | "typename"
                | "union"
                | "unsigned"
                | "using"
                | "virtual"
                | "void"
                | "volatile"
                | "wchar_t"
                | "while"
                | "xor"
                | "xor_eq"
        ) || package.contains("__")
            || package.starts_with('_')
    } else {
        matches!(
            package.as_str(),
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "try"
                | "while"
                | "with"
                | "yield"
        )
    };
    if keyword {
        return Err(format!("Create {label} Project: Choose a Name That Does Not Normalize to the {label} Keyword {package}").into());
    }
    let dependency = if matches!(language, Language::Rust | Language::Cpp) { "dokime" } else { "dokime_sdk" };
    if package == dependency {
        return Err(format!("Create {label} Project: Choose a Name Other Than {dependency} to Avoid Shadowing the SDK").into());
    }
    Ok((name.to_owned(), package))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::{error::Error, fs, path::Path};

    use super::{Args, CPP, CSHARP, Language, PYTHON, RUST, listed, project_names, project_title, run};
    use crate::settings::Settings;

    #[test]
    fn checkout_argument_wins_over_environment() -> Result<(), Box<dyn Error>> {
        let argument = tempfile::tempdir()?;
        let environment = tempfile::tempdir()?;
        assert_eq!(
            super::source_checkout(Some(argument.path().into()), Some(environment.path().into()))?
                .map(|path| path.canonicalize())
                .transpose()?,
            Some(argument.path().canonicalize()?)
        );
        assert_eq!(
            super::source_checkout(None, Some(environment.path().into()))?.map(|path| path.canonicalize()).transpose()?,
            Some(environment.path().canonicalize()?)
        );
        assert_eq!(super::source_checkout(None, None)?, None);
        Ok(())
    }

    #[test]
    fn csharp_projects_rename_the_plugin_identifier_and_namespace() -> Result<(), Box<dyn Error>> {
        let files = vec![(
            "src/Example/Plugin/ExamplePlugin.cs".to_owned(),
            b"namespace Example.Plugin; Identifier => \"starter_project\"; [Operation(\"starter_project.echo\")]".to_vec(),
        )];
        let renamed = super::csharp_files(Path::new("My-Project"), files, None)?;
        let (relative, bytes) = &renamed[0];
        assert_eq!(relative, "src/MyProject/Plugin/MyProjectPlugin.cs");
        let text = str::from_utf8(bytes)?;
        assert!(
            text.contains("namespace MyProject.Plugin;") && text.contains("\"my_project\"") && text.contains("\"my_project.echo\""),
            "{text}"
        );
        Ok(())
    }

    #[test]
    fn checkout_writes_native_local_sdk_dependencies() -> Result<(), Box<dyn Error>> {
        let checkout = tempfile::tempdir()?;
        for (language, relative, input, expected) in [
            (
                Language::Python,
                "pyproject.toml",
                "[project]\nname = 'example'\n\n[tool.uv.sources]\ndokime-sdk = { path = '../..', editable = true }\n",
                "dokime-sdk = { path = ",
            ),
            (Language::Rust, "Cargo.toml", "[dependencies]\ndokime = '0.1.5'\n", "[dependencies.dokime]"),
            (
                Language::Csharp,
                "src/Example/Example.csproj",
                "<Project>\n<PackageReference Include=\"Dokime\" Version=\"0.1.0-dev\" />\n</Project>",
                "<ProjectReference Include=",
            ),
            (Language::Cpp, "CMakeLists.txt", "if(DOKIME_SDK_URL)\nendif()\nfind_package(Dokime CONFIG REQUIRED)", "add_subdirectory("),
        ] {
            let text = super::local_dependency(language, relative, input.into(), Some(checkout.path()))?;
            assert!(text.contains(expected), "{text}");
            assert!(text.contains(&checkout.path().to_string_lossy().replace('\\', "/")), "{text}");
            assert!(!text.contains("PackageReference"));
            assert!(!text.contains("FetchContent"));
            assert!(!text.contains("../.."), "{text}");
            if matches!(language, Language::Python) {
                text.parse::<toml::Table>()?;
            }
        }
        Ok(())
    }

    #[test]
    fn missing_checkout_starter_names_the_required_path() -> Result<(), Box<dyn Error>> {
        let checkout = tempfile::tempdir()?;
        for (language, folder) in [
            (Language::Rust, "rust/examples/starter"),
            (Language::Python, "python/examples/starter"),
            (Language::Csharp, "csharp/examples/Starter"),
            (Language::Cpp, "cpp/examples/starter"),
        ] {
            let missing = checkout.path().join("sdk").join(folder);
            let error = super::starter_files(language, &[], Some(checkout.path())).unwrap_err().to_string();
            assert!(error.replace('\\', "/").contains(&missing.to_string_lossy().replace('\\', "/")), "{error}");
        }
        Ok(())
    }

    #[test]
    fn every_buildable_starter_embeds_project_configuration() {
        for (files, folders) in [(RUST, &[""][..]), (PYTHON, &[""][..]), (CSHARP, &[""][..]), (CPP, &[""][..])] {
            for folder in folders {
                for name in ["dokime.toml", "mise.toml", ".gitignore", ".gitattributes"] {
                    let relative = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
                    assert!(files.iter().any(|(path, _)| *path == relative), "{relative}");
                }
            }
        }
    }

    #[test]
    fn the_release_checksums_name_the_sdk_exactly() {
        let checksums = "aa  dokime-cpp-1.0.0-x.zip.old\nbb  dokime-cpp-1.0.0-x.zip\n";
        assert_eq!(listed(checksums, "dokime-cpp-1.0.0-x.zip"), Some("bb"));
        assert_eq!(listed(checksums, "dokime-cpp-1.0.0-y.zip"), None);
    }

    #[test]
    fn python_display_titles_follow_project_names() {
        assert_eq!(project_title("my-project"), "My Project");
        assert_eq!(project_title("number-of-rows"), "Number of Rows");
        assert_eq!(project_title("the-test-and-the-result"), "The Test and the Result");
        assert_eq!(project_title("read_it_in"), "Read It In");
    }

    #[test]
    fn python_project_names_are_safe_import_packages() {
        assert_eq!(project_names(Path::new("My-Project"), Language::Python).unwrap(), ("My-Project".into(), "my_project".into()));
        for name in ["---", "123", "1-name", "class", "await", "dokime-sdk", "DOKIME_SDK"] {
            assert!(project_names(Path::new(name), Language::Python).is_err(), "{name}");
        }
    }

    #[test]
    fn rust_project_names_follow_rust_identifiers() {
        assert_eq!(project_names(Path::new("class"), Language::Rust).unwrap(), ("class".into(), "class".into()));
        assert_eq!(project_names(Path::new("My-Project"), Language::Rust).unwrap(), ("My-Project".into(), "my_project".into()));
        for name in ["type", "match", "gen", "Self", "dokime", "my project", "name!", "_private"] {
            assert!(project_names(Path::new(name), Language::Rust).is_err(), "{name}");
        }
    }

    #[tokio::test]
    async fn cpp_starter_has_one_root_and_two_executables() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let project = directory.path().join("created-starter");
        let checksum = "a".repeat(64);
        run(
            Args {
                path: project.clone(),
                lang: Language::Cpp,
                from: None,
                sdk_url: Some("https://example.test/sdk.tar.gz".into()),
                sdk_sha256: Some(checksum.clone()),
            },
            Settings::default(),
        )
        .await?;
        assert!(project.join("src/plugin/main.cpp").is_file());
        assert!(project.join("src/client/main.cpp").is_file());
        assert!(project.join("src/plugin/suites/capture/confirmation.cpp").is_file());
        assert!(!project.join("plugin").exists());
        assert!(!project.join("test").exists());
        let presets: serde_json::Value = serde_json::from_slice(&fs::read(project.join("CMakePresets.json"))?)?;
        assert_eq!(presets["configurePresets"][0]["cacheVariables"]["DOKIME_SDK_SHA256"], checksum);
        assert!(fs::read_to_string(project.join("src/plugin.hpp"))?.contains("namespace created_starter"));
        assert!(fs::read_to_string(project.join("src/plugin.cpp"))?.contains("\"created_starter\")"));
        for name in ["class", "namespace", "dokime", "__reserved"] {
            assert!(project_names(Path::new(name), Language::Cpp).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn python_substitutes_package_paths_and_project_text() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let project = directory.path().join("My-Project");
        run(
            Args {
                path: project.clone(),
                lang: Language::Python,
                from: None,
                sdk_url: None,
                sdk_sha256: None,
            },
            Settings::default(),
        )
        .await?;
        let manifest = fs::read_to_string(project.join("pyproject.toml"))?;
        assert!(manifest.contains("name = \"My-Project\""));
        assert!(manifest.contains("module-name = \"my_project\""));
        assert!(manifest.contains("\"dokime-sdk~="), "{manifest}");
        assert!(!manifest.contains("[tool.uv.sources]") && !manifest.contains("git+"), "{manifest}");
        let tools = fs::read_to_string(project.join("mise.toml"))?;
        assert!(tools.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))), "{tools}");
        let launch = fs::read_to_string(project.join("dokime.toml"))?;
        assert!(launch.contains("my_project.plugin"));
        assert!(launch.contains("label = \"My Project\""));
        let plugin = fs::read_to_string(project.join("src/my_project/plugin/__init__.py"))?;
        assert!(plugin.contains("from my_project.plugin."));
        for path in ["src/my_project/__init__.py", "tests/__init__.py"] {
            assert!(project.join(path).is_file(), "{path}");
        }
        for path in ["src/my_project/plugin/operations/__init__.py", "src/my_project/plugin/suites/__init__.py"] {
            assert!(!project.join(path).exists(), "{path}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn python_fills_an_existing_folder_and_keeps_its_tool_pin() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let project = directory.path().join("bench-tests");
        fs::create_dir_all(project.join(".git"))?;
        let pin = "# Team Pin\n[tools.\"github:stokker-technologies/dokime\"]\nversion = \"0.1.19\"\nmatching = \"dokime-cli\"\n";
        fs::write(project.join("mise.toml"), pin)?;
        let args = Args {
            path: project.clone(),
            lang: Language::Python,
            from: None,
            sdk_url: None,
            sdk_sha256: None,
        };
        run(args, Settings::default()).await?;

        // The Folder's Pin and Comments Stay, and the Starter Adds Its Other Tools and Its Tasks.
        let tools = fs::read_to_string(project.join("mise.toml"))?;
        assert!(tools.contains(pin), "{tools}");
        let tools: toml::Table = tools.parse()?;
        assert_eq!(tools["tools"]["github:stokker-technologies/dokime"]["version"].as_str(), Some("0.1.19"));
        assert!(tools["tools"]["uv"].is_str());
        assert!(tools["tasks"]["dev"]["run"].is_str());

        // Identifiers Follow the Folder, So Several Created Plugins Share One Host.
        let plugin = fs::read_to_string(project.join("src/bench_tests/plugin/__init__.py"))?;
        assert!(plugin.contains("identifier = \"bench_tests\""), "{plugin}");
        assert!(fs::read_to_string(project.join("tests/test_plugin.py"))?.contains("\"bench_tests.capture.confirmation\""));
        assert!(project.join(".git").is_dir());
        Ok(())
    }

    #[tokio::test]
    async fn existing_starter_files_are_never_overwritten() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let project = directory.path().join("kept");
        fs::create_dir(&project)?;
        fs::write(project.join("README.md"), "Mine")?;
        let args = Args {
            path: project.clone(),
            lang: Language::Python,
            from: None,
            sdk_url: None,
            sdk_sha256: None,
        };
        let error = run(args, Settings::default()).await.unwrap_err().to_string();
        assert!(error.contains("Already Holds README.md;"), "{error}");
        assert_eq!(fs::read_to_string(project.join("README.md"))?, "Mine");
        assert_eq!(fs::read_dir(&project)?.count(), 1);
        Ok(())
    }

    #[test]
    fn dokime_new_defaults_to_a_python_project_in_the_current_folder() {
        let cli = <crate::cli::Cli as clap::Parser>::try_parse_from(["dokime", "plugin", "new"]).unwrap();
        let Some(crate::commands::Command::Plugin(super::super::Command::New(args))) = cli.command else { panic!("Parse Create Project") };
        assert_eq!(args.path, std::path::PathBuf::from("."));
        assert!(matches!(args.lang, Language::Python));
    }

    #[tokio::test]
    async fn python_starters_leave_dependency_locking_to_the_user() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let project = directory.path().join("python");
        let args = Args {
            path: project.clone(),
            lang: Language::Python,
            from: None,
            sdk_url: None,
            sdk_sha256: None,
        };
        run(args, Settings::default()).await?;

        assert!(project.join("pyproject.toml").is_file());
        assert!(project.join("src/python/plugin/__main__.py").is_file());
        assert!(!project.join("plugin").exists());
        assert!(!project.join("test").exists());
        let mut pending = vec![project];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                assert_ne!(entry.file_name(), "uv.lock", "{}", entry.path().display());
                if entry.file_type()?.is_dir() {
                    pending.push(entry.path());
                }
            }
        }
        Ok(())
    }
}

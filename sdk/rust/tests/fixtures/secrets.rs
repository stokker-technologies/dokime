/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secret Admission Fixture

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::env;

// Third Party Imports

// Local Imports
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::{Metadata, SecretDeclaration, SettingDeclaration, SettingValue, setting_value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
#[dokime(package = "secret_fixture")]
struct Parameters {
    identifier: String,
}

#[derive(dokime::Record)]
#[dokime(package = "secret_fixture")]
struct ReadResult {
    value: String,
    refusal: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let declared = |identifier: &str, default: Option<&str>| SecretDeclaration {
        metadata: Some(Metadata {
            identifier: identifier.into(),
            label: "Declared Secret".into(),
            ..Default::default()
        }),
        required: true,
        default: default.map(Into::into),
    };
    let (plugin, secrets) = if env::var_os("DOKIME_SECRET_FIXTURE_DEFAULTS").is_some() {
        let secrets = vec![declared("example.ftp_password", Some("factory-password")), declared("example.ftp_user", Some("factory-user"))];
        ("secret_defaults", secrets)
    } else if env::var_os("DOKIME_SECRET_FIXTURE_OWNER").is_some() {
        ("secret_owner", vec![declared("secrets.other", None)])
    } else {
        ("secret_reader", vec![declared("secrets.owned", None)])
    };
    let template = Template {
        id: "read".into(),
        label: "Read Secret".into(),
        records: vec![Record::<ReadResult>::new("read_result", "Secret Read").into()],
        parameters: TemplateParameters::of(Parameters {
            identifier: secrets[0].metadata.as_ref().unwrap().identifier.clone(),
        }),
        steps: vec![Step::new("Read Secret", read)],
        ..Template::of::<()>()
    };
    let suite = Suite {
        id: format!("{plugin}.secrets"),
        label: "Secret Reader".into(),
        templates: vec![template],
        ..Suite::of::<()>()
    };
    let text = SettingDeclaration {
        minimum: None,
        maximum: None,
        name: "secrets.text".into(),
        title: "Text Setting".into(),
        description: String::new(),
        default: Some(SettingValue {
            value: Some(setting_value::Value::Text(String::new())),
        }),
        ..Default::default()
    };
    Plugin {
        id: plugin.into(),
        secrets,
        settings: vec![text],
        suites: vec![suite],
        ..Plugin::of::<()>("1.0.0")
    }
    .run()
}

async fn read(ctx: &Context) -> Result<()> {
    let identifier = ctx.parameters::<Parameters>()?.identifier;
    let result = match ctx.secret(&identifier).await {
        Ok(secret) => ReadResult {
            value: String::from_utf8(secret).map_err(|error| Error::Invalid(error.to_string()))?,
            refusal: String::new(),
        },
        Err(error) => ReadResult {
            value: String::new(),
            refusal: error.to_string(),
        },
    };
    ctx.record(&Record::new("read_result", "Secret Read"), result).await?;
    Ok(())
}

/* === Tests === */

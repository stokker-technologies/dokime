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
use dokime::{Secret, Setting, SettingKind};

/* === Constants === */

const PASSWORD: Secret = Secret {
    default: Some("factory-password"),
    ..Secret::new("Declared Secret", "example.ftp_password")
};
const USER: Secret = Secret {
    default: Some("factory-user"),
    ..Secret::new("Declared Secret", "example.ftp_user")
};
const OTHER: Secret = Secret::new("Declared Secret", "secrets.other");
const OWNED: Secret = Secret::new("Declared Secret", "secrets.owned");
/// A Text Setting's Identifier, Which No Plugin Declares as a Secret.
const TEXT: Secret = Secret::new("Text Setting", "secrets.text");

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct Parameters {
    #[dokime(label = "Secret Identifier")]
    identifier: String,
}

#[derive(dokime::Record)]
#[dokime(package = "secret_fixture", label = "Secret Read")]
struct ReadResult {
    #[dokime(label = "Value")]
    value: String,
    #[dokime(label = "Refusal")]
    refusal: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let (plugin, secrets) = if env::var_os("DOKIME_SECRET_FIXTURE_DEFAULTS").is_some() {
        let secrets = vec![PASSWORD, USER];
        ("secret_defaults", secrets)
    } else if env::var_os("DOKIME_SECRET_FIXTURE_OWNER").is_some() {
        ("secret_owner", vec![OTHER])
    } else {
        ("secret_reader", vec![OWNED])
    };
    let template = Template {
        identifier: "read".into(),
        label: "Read Secret".into(),
        records: vec![ReadResult::record().into()],
        parameters: TemplateParameters::of::<Parameters>(),
        steps: vec![Step::new("Read Secret", read)],
        ..Template::of::<()>()
    };
    let suite = Suite {
        identifier: format!("{plugin}.secrets"),
        label: "Secret Reader".into(),
        templates: vec![template],
        ..Suite::of::<()>()
    };
    let text = Setting {
        identifier: "secrets.text".into(),
        label: "Text Setting".into(),
        description: String::new(),
        kind: SettingKind::Text {
            default: String::new(),
            choices: Vec::new(),
        },
        required: false,
    };
    Plugin {
        identifier: plugin.into(),
        label: "Secrets".into(),
        secrets,
        settings: vec![text],
        suites: vec![suite],
        ..Plugin::of::<()>("1.0.0")
    }
    .run()
}

async fn read(ctx: &Context) -> Result<()> {
    let identifier = ctx.parameters::<Parameters>()?.identifier;
    let secret = [PASSWORD, USER, OTHER, OWNED, TEXT]
        .into_iter()
        .find(|secret| secret.identifier == identifier)
        .ok_or_else(|| Error::Invalid(format!("Read Secret: Declare {identifier} in the Fixture")))?;
    let result = match ctx.secret(&secret).await {
        Ok(secret) => ReadResult {
            value: String::from_utf8(secret).map_err(|error| Error::Invalid(error.to_string()))?,
            refusal: String::new(),
        },
        Err(error) => ReadResult {
            value: String::new(),
            refusal: error.to_string(),
        },
    };
    ctx.record(result).await?;
    Ok(())
}

/* === Tests === */

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Data

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::Suites;
use dokime::ValueType;
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::{DataExpression, Setting, SettingKind, encoding};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct Inputs {
    #[dokime(label = "Limit", unit = "°C", default = 70.0)]
    limit: f64,
    #[dokime(label = "Channels", default = [1, 3])]
    channels: Vec<u32>,
    #[dokime(label = "Serial Number")]
    serial: Option<String>,
}

#[derive(dokime::Parameters)]
struct Unbounded {
    #[dokime(label = "Limit", default = f64::NAN)]
    limit: f64,
}

#[derive(dokime::Stream)]
#[dokime(package = "data")]
struct Readings {
    #[dokime(label = "Value")]
    value: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "data")]
struct Status {
    #[dokime(label = "State")]
    state: String,
}

#[derive(dokime::Message)]
struct Payload {
    signed: i64,
    bytes: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[test]
fn telemetry_at_records_preserves_owned_operands_and_optional_tolerance() -> Result<()> {
    let sampled = Readings::value().at(Status::record(), None);
    let bounded = Readings::value().at(Status::record(), Duration::from_millis(500));
    let bytes = encoding::Message::encode_to_vec(&bounded);
    let decoded = <DataExpression as encoding::Message>::decode(bytes.as_slice()).map_err(|error| Error::Invalid(error.to_string()))?;
    assert_eq!(decoded.at_record().unwrap().record_type, "status");
    assert_eq!(decoded.at_record().unwrap().within_s, Some(0.5));
    assert_eq!(sampled.at_record().unwrap().within_s, None);
    Ok(())
}

#[test]
fn compose_typed_data_and_refuse_invalid_declarations_at_startup() -> Result<()> {
    // Define Parameters from Data and Compose a Suite by Value.
    let template = Template {
        identifier: "case".into(),
        label: "Data Case".into(),
        parameters: TemplateParameters::of::<Inputs>(),
        ..Template::of::<()>()
    };
    let echo = Operation::new("data.echo", Visibility::Public, async |_: &operations::Context, request: Payload| Ok(request));
    let enabled = Setting {
        identifier: "enabled".into(),
        label: "Enabled".into(),
        description: String::new(),
        kind: SettingKind::Flag { default: true },
        required: false,
    };
    let declarations = Plugin {
        identifier: "data".into(),
        operations: vec![echo],
        settings: vec![enabled],
        suites: vec![suite("data.data", "Data", vec![template])],
        ..Plugin::of::<()>("1.0.0")
    }
    .declarations()?;
    let section = declarations.sections.iter().find(|section| section.r#type == "dokime.model.v1.Suites").expect("Suites Section");
    let suites = <Suites as encoding::Message>::decode(section.payload.as_slice()).map_err(|error| Error::Invalid(error.to_string()))?;
    let parameters = &suites.suites[0].templates[0].parameters;
    assert_eq!(parameters[1].element_type, ValueType::UnsignedInteger as i32);
    assert_eq!(parameters[1].r#type, ValueType::List as i32);

    // Preserve Signed Data and Bytes Through the Public Data Derive.
    let payload = Payload { signed: -9, bytes: vec![0, 255] };
    let bytes = encoding::Message::encode_to_vec(&payload);
    let decoded = <Payload as encoding::Message>::decode(bytes.as_slice()).map_err(|error| Error::Invalid(error.to_string()))?;
    assert_eq!(decoded.signed, -9);
    assert_eq!(decoded.bytes, [0, 255]);
    assert!(declarations.sections.iter().any(|section| section.r#type == "harmos.model.v1.SettingsDeclarations"));

    // Reject Duplicate Step Identifiers Before Serving Any Request.
    let same = || Step {
        identifier: "same".into(),
        ..Step::new("Same", async |_: &Context| Ok(()))
    };
    let template = Template {
        identifier: "duplicate".into(),
        label: "Duplicate".into(),
        steps: vec![same(), same()],
        ..Template::of::<()>()
    };
    assert!(plugin(vec![suite("data.data", "Data", vec![template])]).declarations().is_err());

    // Reject Duplicate Templates Across Suites and Nonfinite Defaults.
    let case = || Template {
        identifier: "case".into(),
        label: "Case".into(),
        ..Template::of::<()>()
    };
    let first = || suite("data.first", "First", vec![case()]);
    assert!(plugin(vec![first(), first()]).declarations().is_err());
    let template = Template {
        identifier: "invalid".into(),
        label: "Invalid".into(),
        parameters: TemplateParameters::of::<Unbounded>(),
        ..Template::of::<()>()
    };
    assert!(plugin(vec![suite("data.data", "Data", vec![template])]).declarations().is_err());
    Ok(())
}

fn suite(id: &str, label: &str, templates: Vec<Template>) -> Suite {
    Suite {
        identifier: id.into(),
        label: label.into(),
        templates,
        ..Suite::of::<()>()
    }
}

fn plugin(suites: Vec<Suite>) -> Plugin {
    Plugin {
        identifier: "data".into(),
        suites,
        ..Plugin::of::<()>("1.0.0")
    }
}

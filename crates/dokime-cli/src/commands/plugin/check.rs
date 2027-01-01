/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Check a Plugin Folder's Declarations Before It Is Bundled or Installed

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::PathBuf,
};

// Third Party Imports
use harmos_protocol::model::Declarations;
use prost::Message;
use prost_reflect::{DescriptorPool, MessageDescriptor, ReflectMessage};
use serde::Serialize;

// Local Imports
use crate::{Result, settings::Settings};
use dokime_protocol::model::{
    DataExpression, Document, FieldContract, Metadata, RecordContracts, StreamContracts, Suites, TestCaseTemplate, data_expression,
    plugin_metadata, transform_expression, written_streams,
};

/* === Constants === */

const SUITES: &str = "dokime.model.v1.Suites";
const RECORDS: &str = "dokime.model.v1.RecordContracts";
const STREAMS: &str = "dokime.model.v1.StreamContracts";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(default_value = ".", help = "Plugin Folder Containing dokime.toml")]
    folder: PathBuf,

    #[arg(long, help = "Print the Findings as JSON")]
    json: bool,
}

/// One Problem in a Plugin's Declarations, Named by the Declaration It Belongs To.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Finding {
    pub(super) level: Level,
    pub(super) subject: String,
    pub(super) message: String,
}

/// What a Template Body May Reference: Its Plugin's Streams and Records, and Its Own Parameters.
struct Scope<'a> {
    plugin: &'a str,
    streams: &'a BTreeMap<String, MessageDescriptor>,
    records: &'a BTreeMap<String, MessageDescriptor>,
    parameters: BTreeSet<&'a str>,
}

/* === Enums === */

/// An Error Breaks the Plugin at Run Time; a Warning Breaks a Convention Readers Rely On.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Level {
    Error,
    Warning,
}

/* === Traits === */

/* === Implementations === */

impl fmt::Display for Finding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        write!(formatter, "{level}: {}: {}", self.subject, self.message)
    }
}

/* === Public Functions === */

pub(crate) async fn run(args: Args, _endpoint: Option<String>, settings: Settings) -> Result<()> {
    let (_, description) = super::project::describe(&args.folder, &settings).await?;
    let findings = findings(&description.id, description.declarations.as_ref());
    if args.json {
        crate::output::line(serde_json::to_string(&findings)?)?;
    } else {
        for finding in &findings {
            crate::output::line(finding)?;
        }
    }
    refuse_errors("Check Plugin", &findings)
}

/// Fail When Any Finding Is an Error, Counting Them So the Author Knows How Much Is Left.
pub(super) fn refuse_errors(action: &str, findings: &[Finding]) -> Result<()> {
    match findings.iter().filter(|finding| finding.level == Level::Error).count() {
        0 => Ok(()),
        1 => Err(format!("{action}: Fix the Error Above").into()),
        count => Err(format!("{action}: Fix the {count} Errors Above").into()),
    }
}

/// Every Finding in a Plugin's Description, Errors First, Then in Declaration Order.
pub(super) fn findings(plugin: &str, declarations: Option<&Declarations>) -> Vec<Finding> {
    let mut findings = Vec::new();
    if let Err(source) = dokime_packaging::bundle::check_identifier(plugin) {
        findings.push(error_at(plugin, &source.to_string()));
    }
    let Some(declarations) = declarations else {
        findings.push(error_at(plugin, "Describe the Plugin's Declarations"));
        return findings;
    };
    if let Some(metadata) = plugin_metadata(declarations) {
        if metadata.identifier != plugin {
            findings.push(error_at(plugin, "Use the Plugin Identifier in Its Metadata"));
        }
        label(&mut findings, "Plugin", &metadata);
    } else {
        findings.push(error_at(plugin, "Describe the Plugin's Metadata"));
    }
    let pool = match declarations.types.clone().map(DescriptorPool::from_file_descriptor_set).transpose() {
        Ok(pool) => pool.unwrap_or_default(),
        Err(source) => {
            findings.push(error_at(plugin, &format!("Rebuild the Message Descriptors: {source}")));
            return findings;
        }
    };
    let operations = declarations.operations.iter().map(|operation| operation.id.as_str()).collect::<BTreeSet<_>>();

    // Streams and Records Resolve Their Rows Once; Every Reference Below Checks Against Them.
    let mut streams = BTreeMap::new();
    let written = written_streams(declarations).unwrap_or_default();
    for stream in declarations.streams.iter().chain(&written) {
        if stream.description.trim().is_empty() {
            findings.push(error_at(&stream.id, "Give the Stream a Label"));
        }
        match pool.get_message_by_name(&stream.row) {
            Some(row) => {
                if streams.insert(stream.id.clone(), row).is_some() {
                    findings.push(error_at(&stream.id, "Give the Stream a Unique Identifier"));
                }
            }
            None => findings.push(error_at(&stream.id, &format!("Declare the Row Message {} in the Plugin's Types", stream.row))),
        }
    }
    let mut records = BTreeMap::new();
    let mut suites = Vec::new();
    for section in &declarations.sections {
        match section.r#type.as_str() {
            RECORDS => match RecordContracts::decode(section.payload.as_slice()) {
                Ok(contracts) => {
                    for record in contracts.records {
                        let metadata = record.metadata.unwrap_or_default();
                        label(&mut findings, "Record", &metadata);
                        match pool.get_message_by_name(&record.message) {
                            Some(message) => {
                                fields(&mut findings, &metadata.identifier, &message, &record.fields);
                                if records.insert(metadata.identifier.clone(), message).is_some() {
                                    findings.push(error_at(&metadata.identifier, "Give the Record a Unique Identifier"));
                                }
                            }
                            None => findings.push(error_at(
                                &metadata.identifier,
                                &format!("Declare the Record Message {} in the Plugin's Types", record.message),
                            )),
                        }
                    }
                }
                Err(source) => findings.push(error_at(plugin, &format!("Rebuild the Record Contracts: {source}"))),
            },
            STREAMS => match StreamContracts::decode(section.payload.as_slice()) {
                Ok(contracts) => {
                    for stream in contracts.streams {
                        match streams.get(&stream.identifier) {
                            Some(row) => fields(&mut findings, &stream.identifier, row, &stream.fields),
                            None => findings.push(error_at(&stream.identifier, "Declare the Stream These Fields Describe")),
                        }
                    }
                }
                Err(source) => findings.push(error_at(plugin, &format!("Rebuild the Stream Contracts: {source}"))),
            },
            SUITES => match Suites::decode(section.payload.as_slice()) {
                Ok(declared) => suites.extend(declared.suites),
                Err(source) => findings.push(error_at(plugin, &format!("Rebuild the Suites: {source}"))),
            },
            _ => (),
        }
    }

    let has_reader = declarations
        .sections
        .iter()
        .filter(|section| section.r#type == "dokime.model.v1.FilesContribution")
        .filter_map(|section| dokime_protocol::model::FilesContribution::decode(section.payload.as_slice()).ok())
        .any(|reader| {
            declarations
                .operations
                .iter()
                .any(|op| op.id == reader.read && op.visibility == harmos_protocol::model::Visibility::Protected as i32)
        });
    for parameter in suites.iter().flat_map(|suite| &suite.templates).flat_map(|template| &template.parameters) {
        if parameter.r#type == dokime_protocol::model::ValueType::File as i32
            && let Some(expression) = &parameter.expression
        {
            use dokime_protocol::model::{Value, parameter_expression, value};
            let name = parameter.metadata.as_ref().map_or("file", |m| m.identifier.as_str());
            if !matches!(&expression.kind, Some(parameter_expression::Kind::Literal(Value {kind: Some(value::Kind::File(input))}))
                if !input.name.is_empty() && !input.name.contains(['/','\\']) && input.sha256.len()==32 && input.file.is_none())
            {
                findings.push(error_at(name, "Declare an Existing Default Asset With Its Name and SHA-256 Digest"));
            }
            if !has_reader {
                findings.push(error_at(name, "Serve Files.Read for the Declared Default Asset"));
            }
        }
    }

    // Suites and Templates Share One Namespace Under the Plugin Identifier.
    let mut identifiers = BTreeSet::new();
    for suite in &suites {
        let metadata = suite.metadata.clone().unwrap_or_default();
        label(&mut findings, "Suite", &metadata);
        if !identifiers.insert(metadata.identifier.clone()) {
            findings.push(error_at(&metadata.identifier, "Give the Suite a Unique Identifier"));
        }
        if !metadata.identifier.starts_with(&format!("{plugin}.")) {
            findings.push(warning_at(&metadata.identifier, &format!("Name the Suite {plugin}.<suite>")));
        }
        for template in &suite.templates {
            let identifier = template.metadata.as_ref().map(|metadata| metadata.identifier.as_str()).unwrap_or_default();
            if !identifiers.insert(identifier.into()) {
                findings.push(error_at(identifier, "Give the Template a Unique Identifier"));
            }
            if !identifier.starts_with(&format!("{}.", metadata.identifier)) {
                findings.push(warning_at(identifier, &format!("Name the Template {}.<template>", metadata.identifier)));
            }
            let scope = Scope {
                plugin,
                streams: &streams,
                records: &records,
                parameters: template
                    .parameters
                    .iter()
                    .filter_map(|parameter| parameter.metadata.as_ref())
                    .map(|metadata| metadata.identifier.as_str())
                    .collect(),
            };
            check_template(&mut findings, template, &operations, &scope);
        }
    }
    findings.sort_by_key(|finding| finding.level);
    findings
}

/* === Private Functions === */

/// Field Contracts Name Each Field of Their Message at Most Once and Give It a Label.
fn fields(findings: &mut Vec<Finding>, owner: &str, message: &MessageDescriptor, contracts: &[FieldContract]) {
    let mut named = BTreeSet::new();
    for contract in contracts {
        let field = format!("{owner}.{}", contract.identifier);
        if message.get_field_by_name(&contract.identifier).is_none() {
            findings.push(error_at(&field, &format!("Describe a Field of {}", message.full_name())));
        }
        if !named.insert(&contract.identifier) {
            findings.push(error_at(&field, "Describe the Field Once"));
        }
        if contract.label.trim().is_empty() {
            findings.push(error_at(&field, "Give the Field a Label"));
        }
    }
}

fn check_template(findings: &mut Vec<Finding>, template: &TestCaseTemplate, operations: &BTreeSet<&str>, scope: &Scope<'_>) {
    let metadata = template.metadata.clone().unwrap_or_default();
    let identifier = metadata.identifier.as_str();
    label(findings, "Template", &metadata);
    for parameter in template.parameters.iter().filter_map(|parameter| parameter.metadata.as_ref()) {
        label(findings, "Parameter", parameter);
    }

    // Every Lifecycle and Step Operation Must Be One the Plugin Serves.
    let lifecycle = [
        ("materialize", Some(&template.materialize)),
        ("initialize", template.initialize.as_ref()),
        ("cleanup", template.cleanup.as_ref()),
    ];
    for (role, operation) in lifecycle.into_iter().filter_map(|(role, operation)| Some((role, operation?))) {
        if !operations.contains(operation.as_str()) {
            findings.push(error_at(identifier, &format!("Serve the {role} Operation {operation}")));
        }
    }
    for step in &template.steps {
        let step_metadata = step.metadata.clone().unwrap_or_default();
        label(findings, "Step", &step_metadata);
        if !operations.contains(step.operation.as_str()) {
            findings.push(error_at(identifier, &format!("Serve the Operation {} of Step {}", step.operation, step_metadata.label)));
        }
    }

    // Documents Read Only What the Plugin Declares.
    for document in template.execution_document.iter().chain(&template.cycle_document) {
        let subject = format!("{identifier} / {}", document.metadata.as_ref().map(|metadata| metadata.label.as_str()).unwrap_or_default());
        for source in [document.validate(), document.validate_card_identities()] {
            if let Err(message) = source {
                findings.push(error_at(&subject, &message));
            }
        }
        for expression in expressions(document) {
            check_expression(findings, &subject, &expression, scope);
        }
    }
}

fn check_expression(findings: &mut Vec<Finding>, subject: &str, expression: &DataExpression, scope: &Scope<'_>) {
    match expression.kind.as_ref() {
        Some(data_expression::Kind::Stream(reference)) => {
            match scope.streams.get(&reference.identifier) {
                Some(row) => field(findings, subject, "Stream", &reference.identifier, row, &reference.field),
                // Another Plugin's Stream Is Checked When Both Run; an Own or Unqualified One Must Be Declared Here.
                None if owned(scope.plugin, &reference.identifier) => {
                    findings.push(error_at(subject, &format!("Declare the Stream {}", reference.identifier)));
                }
                None => (),
            }
        }
        Some(data_expression::Kind::Record(reference)) => match scope.records.get(&reference.identifier) {
            Some(message) => field(findings, subject, "Record", &reference.identifier, message, &reference.field),
            None => findings.push(error_at(subject, &format!("Declare the Record {}", reference.identifier))),
        },
        Some(data_expression::Kind::Parameter(parameter)) if !scope.parameters.contains(parameter.as_str()) => {
            findings.push(error_at(subject, &format!("Declare the Parameter {parameter} on the Template")));
        }
        Some(data_expression::Kind::Transform(transform)) => {
            if let Some(transform_expression::Kind::At(at)) = &transform.kind
                && !scope.records.contains_key(&at.record_type)
            {
                findings.push(error_at(subject, &format!("Declare the Record {}", at.record_type)));
            }
        }
        _ => (),
    }
    for operand in expression.operands() {
        check_expression(findings, subject, operand, scope);
    }
}

/// Every Data Expression a Document Holds, Found by Walking Its Message Tree So New Card Kinds Need No Change Here.
fn expressions(document: &Document) -> Vec<DataExpression> {
    let mut found = Vec::new();
    let mut pending = vec![document.transcode_to_dynamic()];
    while let Some(message) = pending.pop() {
        if message.descriptor().full_name() == "dokime.model.v1.DataExpression" {
            found.extend(DataExpression::decode(message.encode_to_vec().as_slice()));
            continue;
        }
        for (_, value) in message.fields() {
            match value {
                prost_reflect::Value::Message(child) => pending.push(child.clone()),
                prost_reflect::Value::List(children) => pending.extend(children.iter().filter_map(|child| child.as_message().cloned())),
                _ => (),
            }
        }
    }
    found
}

/// A Field Path Such as `phase.voltage_v` Must Name a Field at Every Step; an Empty Path Reads the Whole Row.
fn field(findings: &mut Vec<Finding>, subject: &str, kind: &str, identifier: &str, row: &MessageDescriptor, path: &str) {
    if path.is_empty() {
        return;
    }
    let mut message = Some(row.clone());
    for segment in path.split('.') {
        let found = message.as_ref().and_then(|message| message.get_field_by_name(segment));
        let Some(found) = found else {
            findings.push(error_at(subject, &format!("Use a Field {kind} {identifier} Declares Instead of {path}")));
            return;
        };
        message = found.kind().as_message().cloned();
    }
}

fn owned(plugin: &str, identifier: &str) -> bool {
    !identifier.contains('.') || identifier.starts_with(&format!("{plugin}."))
}

/// Readers See Labels, Never Raw Identifiers.
fn label(findings: &mut Vec<Finding>, kind: &str, metadata: &Metadata) {
    if metadata.label.trim().is_empty() {
        let finding = if kind == "Plugin" { error_at } else { warning_at };
        findings.push(finding(&metadata.identifier, &format!("Give the {kind} a Label")));
    } else if metadata.label == metadata.identifier && metadata.identifier.contains(['.', '_']) {
        findings.push(warning_at(&metadata.identifier, &format!("Give the {kind} a Readable Label Instead of Its Identifier")));
    }
}

fn error_at(subject: &str, message: &str) -> Finding {
    Finding {
        level: Level::Error,
        subject: subject.into(),
        message: message.into(),
    }
}

fn warning_at(subject: &str, message: &str) -> Finding {
    Finding {
        level: Level::Warning,
        subject: subject.into(),
        message: message.into(),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use harmos_protocol::model::{Declarations, OperationContract, Section as Contribution, StreamDeclaration};
    use prost::Message;

    use super::{Level, findings};
    use dokime_protocol::model::{
        DataExpression, Document, FieldContract, FieldReference, Metadata, RecordContract, RecordContracts, Section, SectionRepeat, Step,
        StreamContract, StreamContracts, Suite, Suites, TestCaseTemplate,
    };

    fn metadata(identifier: &str, label: &str) -> Option<Metadata> {
        Some(Metadata {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        })
    }

    /// A Plugin Whose One Template Reads the Given Expressions and Runs the Given Step Operation.
    fn plugin(expressions: Vec<DataExpression>, step: &str, templates: usize) -> Declarations {
        let sections = expressions
            .into_iter()
            .map(|value| Section {
                repeat: Some(SectionRepeat { value: Some(value), ..Default::default() }),
                ..Default::default()
            })
            .collect();
        let document = Document {
            metadata: metadata("report", "Report"),
            sections,
        };
        let template = TestCaseTemplate {
            metadata: metadata("demo.suite.case", "Case"),
            materialize: "demo.suite.case.materialize".into(),
            steps: vec![Step {
                metadata: metadata("run", "Run"),
                operation: step.into(),
                ..Default::default()
            }],
            execution_document: Some(document.clone()),
            cycle_document: Some(document),
            ..Default::default()
        };
        let suites = Suites {
            suites: vec![Suite {
                metadata: metadata("demo.suite", "Suite"),
                templates: vec![template; templates],
                ..Default::default()
            }],
        };
        let records = RecordContracts {
            records: vec![RecordContract {
                metadata: metadata("demo.fault", "Fault"),
                message: "dokime.model.v1.Metadata".into(),
                ..Default::default()
            }],
        };
        Declarations {
            operations: ["demo.suite.case.materialize", "demo.suite.case.run"]
                .map(|id| OperationContract { id: id.into(), ..Default::default() })
                .into(),
            streams: vec![StreamDeclaration {
                id: "demo.readings".into(),
                row: "dokime.model.v1.Metadata".into(),
                description: "Readings".into(),
                ..Default::default()
            }],
            sections: vec![
                Contribution {
                    r#type: "dokime.model.v1.Metadata".into(),
                    payload: Metadata::new("demo", "Demo").encode_to_vec(),
                },
                Contribution {
                    r#type: "dokime.model.v1.Suites".into(),
                    payload: suites.encode_to_vec(),
                },
                Contribution {
                    r#type: "dokime.model.v1.RecordContracts".into(),
                    payload: records.encode_to_vec(),
                },
            ],
            types: Some(Message::decode(dokime_protocol::FILE_DESCRIPTOR_SET).unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn missing_or_malformed_plugin_metadata_fails() {
        let mut declarations = plugin(Vec::new(), "demo.suite.case.run", 1);
        let expected = super::error_at("demo", "Describe the Plugin's Metadata");
        let section = declarations.sections.iter_mut().find(|section| section.r#type == "dokime.model.v1.Metadata").unwrap();
        section.payload = vec![0xff];
        assert!(findings("demo", Some(&declarations)).contains(&expected));
        declarations.sections.retain(|section| section.r#type != "dokime.model.v1.Metadata");
        assert_eq!(findings("demo", Some(&declarations)), [expected]);
    }

    #[test]
    fn plugin_metadata_must_match_the_plugin_and_have_a_label() {
        let mut declarations = plugin(Vec::new(), "demo.suite.case.run", 1);
        let section = declarations.sections.iter_mut().find(|section| section.r#type == "dokime.model.v1.Metadata").unwrap();
        section.payload = Metadata::new("other", " ").encode_to_vec();
        let found = findings("demo", Some(&declarations));
        assert!(found.contains(&super::error_at("demo", "Use the Plugin Identifier in Its Metadata")));
        assert!(found.contains(&super::error_at("other", "Give the Plugin a Label")));
    }

    #[test]
    fn streams_without_a_label_fail() {
        let mut declarations = plugin(Vec::new(), "demo.suite.case.run", 1);
        declarations.streams[0].description = " ".into();
        assert!(findings("demo", Some(&declarations)).contains(&super::error_at("demo.readings", "Give the Stream a Label")));
    }

    #[test]
    fn described_fields_belong_to_their_message_once_and_have_a_label() {
        let mut declarations = plugin(Vec::new(), "demo.suite.case.run", 1);
        let field = |identifier: &str, label: &str| FieldContract {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        };
        let contracts = StreamContracts {
            streams: vec![
                StreamContract {
                    identifier: "demo.readings".into(),
                    fields: vec![field("label", "Label"), field("label", " "), field("voltage", "Voltage")],
                    ..Default::default()
                },
                StreamContract {
                    identifier: "demo.missing".into(),
                    ..Default::default()
                },
            ],
        };
        declarations.sections.push(Contribution {
            r#type: super::STREAMS.into(),
            payload: contracts.encode_to_vec(),
        });
        assert_eq!(
            findings("demo", Some(&declarations)),
            [
                super::error_at("demo.readings.label", "Describe the Field Once"),
                super::error_at("demo.readings.label", "Give the Field a Label"),
                super::error_at("demo.readings.voltage", "Describe a Field of dokime.model.v1.Metadata"),
                super::error_at("demo.missing", "Declare the Stream These Fields Describe"),
            ]
        );
    }

    #[test]
    fn declared_references_and_peer_streams_pass() {
        let expressions = vec![
            FieldReference::new("demo.readings").field("label"),
            FieldReference::new("host.cpu").field("load"),
            DataExpression {
                kind: Some(dokime_protocol::model::data_expression::Kind::Record(FieldReference {
                    identifier: "demo.fault".into(),
                    field: "identifier".into(),
                })),
                ..Default::default()
            },
        ];
        assert_eq!(findings("demo", Some(&plugin(expressions, "demo.suite.case.run", 1))), Vec::new());
    }

    #[test]
    fn undeclared_streams_fields_operations_and_duplicates_are_errors() {
        let limit = DataExpression {
            kind: Some(dokime_protocol::model::data_expression::Kind::Parameter("limit".into())),
            ..Default::default()
        };
        let missing = FieldReference::new("demo.missing").field("value") - limit;
        let expressions = vec![FieldReference::new("demo.readings").field("voltage"), missing];
        let found = findings("demo", Some(&plugin(expressions, "demo.suite.case.absent", 2)));
        let errors =
            found.iter().filter(|finding| finding.level == Level::Error).map(|finding| finding.message.as_str()).collect::<Vec<_>>();
        assert!(errors.contains(&"Use a Field Stream demo.readings Declares Instead of voltage"), "{errors:?}");
        assert!(errors.contains(&"Declare the Stream demo.missing"), "{errors:?}");
        assert!(errors.contains(&"Declare the Parameter limit on the Template"), "{errors:?}");
        assert!(errors.contains(&"Serve the Operation demo.suite.case.absent of Step Run"), "{errors:?}");
        assert!(errors.contains(&"Give the Template a Unique Identifier"), "{errors:?}");
    }

    #[test]
    fn raw_identifier_labels_and_bad_plugin_names_are_reported() {
        let mut declarations = plugin(Vec::new(), "demo.suite.case.run", 1);
        let section = declarations.sections.iter_mut().find(|section| section.r#type == super::SUITES).unwrap();
        let mut suites = Suites::decode(section.payload.as_slice()).unwrap();
        suites.suites[0].metadata = metadata("demo.suite", "demo.suite");
        section.payload = suites.encode_to_vec();
        let found = findings("Demo", Some(&declarations));
        assert_eq!(found[0].level, Level::Error);
        assert!(found.iter().any(|finding| finding.level == Level::Warning && finding.message.contains("Readable Label")), "{found:?}");
    }
}

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bounded Document Expansion

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result};
use dokime_storage::{ExecutionCut, Store};
use prost::Message;
use sha2::{Digest, Sha256};

use dokime_protocol::model::Document;
use dokime_protocol::model::DocumentFilter;
use dokime_protocol::model::FilterOperator;
use dokime_protocol::model::PlotFilter;
use dokime_protocol::model::Section;
use dokime_protocol::model::Value;
use dokime_protocol::model::data_expression;
use dokime_protocol::model::for_each_leaf_mut;
use dokime_protocol::model::value;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Expansion {
    pub document: Document,
    pub next: Option<usize>,
}
struct Reader<'a> {
    store: &'a Store,
    cuts: &'a [&'a ExecutionCut],
    page_size: usize,
    skip: usize,
    remaining: usize,
    visited: usize,
    more: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Reader<'_> {
    fn section(&mut self, section: &Section, filters: &[PlotFilter], path: &str, suffix: &str, depth: usize) -> Result<Vec<Section>> {
        if depth > 32 {
            return Err(Error::Invalid("Expand Document: Reduce Section Nesting to 32 Levels".into()));
        }
        if self.more {
            return Ok(Vec::new());
        }
        if let Some(repeat) = &section.repeat {
            let expression =
                repeat.value.as_ref().ok_or_else(|| Error::Invalid("Expand Document: Supply the Repeat Value Expression".into()))?;
            let mut offset = 0;
            let mut output = Vec::new();
            loop {
                let (values, _) =
                    self.store.document_distinct(self.cuts, expression, repeat.order_by.as_ref(), filters, offset, self.page_size)?;
                if values.is_empty() {
                    break;
                }
                for value in values {
                    let key = Sha256::digest(value.encode_to_vec()).iter().take(16).map(|byte| format!("{byte:02x}")).collect::<String>();
                    let next_suffix = format!("{suffix}.{key}");
                    let filter = PlotFilter {
                        expression: Some(expression.clone()),
                        operator: FilterOperator::Eq as i32,
                        value: Some(value.clone()),
                    };
                    let mut inherited = filters.to_vec();
                    inherited.push(filter);
                    let mut instance = section.clone();
                    instance.repeat = None;
                    let mut metadata = instance.metadata.clone().unwrap_or_default();
                    metadata.identifier = path.into();
                    let label = display(&value);
                    metadata.label = repeat.label_template.replace("{value}", &label);
                    let field = match expression.kind.as_ref() {
                        Some(data_expression::Kind::Stream(reference) | data_expression::Kind::Record(reference)) => {
                            Some(reference.field.as_str())
                        }
                        Some(data_expression::Kind::Parameter(key) | data_expression::Kind::Dimension(key)) => Some(key.as_str()),
                        _ => None,
                    };
                    if let Some(field) = field {
                        metadata.label = metadata.label.replace(&format!("{{{field}}}"), &label);
                    }
                    instance.metadata = Some(metadata);
                    output.extend(self.section(&instance, &inherited, path, &next_suffix, depth + 1)?);
                    offset += 1;
                    if self.more {
                        return Ok(output);
                    }
                }
            }
            return Ok(output);
        }
        let include = self.visited >= self.skip;
        if include && self.remaining == 0 {
            self.more = true;
            return Ok(Vec::new());
        }
        self.visited += 1;
        let mut result = section.clone();
        result.sections.clear();
        result.repeat = None;
        let metadata = result.metadata.get_or_insert_default();
        metadata.identifier = format!("{path}{suffix}");
        if include {
            self.remaining -= 1;
            let mut index = 0;
            for_each_leaf_mut(&mut result.cards, &mut |card| {
                let metadata = card.metadata.get_or_insert_default();
                if metadata.identifier.is_empty() {
                    metadata.identifier = format!("{path}.card-{index}");
                }
                metadata.identifier.push_str(suffix);
                if let Some(dokime_protocol::model::card::Body::Plot(plot)) = &mut card.body {
                    let plot_id = &mut plot.metadata.get_or_insert_default().identifier;
                    if plot_id.is_empty() {
                        plot_id.clone_from(&metadata.identifier);
                    } else {
                        plot_id.push_str(suffix);
                    }
                }
                card.filters.extend(filters.iter().map(|filter| DocumentFilter {
                    expression: filter.expression.clone(),
                    operator: filter.operator,
                    value: filter.value.clone(),
                }));
                index += 1;
            });
        } else {
            result.cards.clear();
        }
        for (index, child) in section.sections.iter().enumerate() {
            let path = child
                .metadata
                .as_ref()
                .filter(|metadata| !metadata.identifier.is_empty())
                .map_or_else(|| format!("{path}.section-{index}"), |metadata| metadata.identifier.clone());
            result.sections.extend(self.section(child, filters, &path, suffix, depth + 1)?);
            if self.more {
                break;
            }
        }
        if include || !result.sections.is_empty() { Ok(vec![result]) } else { Ok(Vec::new()) }
    }
}

/* === Public Functions === */

pub fn expand(store: &Store, cuts: &[&ExecutionCut], document: &Document, offset: usize, page_size: usize) -> Result<Expansion> {
    document.validate().map_err(Error::Invalid)?;
    let mut reader = Reader {
        store,
        cuts,
        page_size: page_size.max(1),
        skip: offset,
        remaining: page_size.max(1),
        visited: 0,
        more: false,
    };
    let mut result = document.clone();
    result.sections.clear();
    for (index, section) in document.sections.iter().enumerate() {
        let path = section
            .metadata
            .as_ref()
            .filter(|metadata| !metadata.identifier.is_empty())
            .map_or_else(|| format!("section-{index}"), |metadata| metadata.identifier.clone());
        result.sections.extend(reader.section(section, &[], &path, "", 0)?);
        if reader.more {
            break;
        }
    }
    Ok(Expansion {
        document: result,
        next: reader.more.then_some(reader.visited),
    })
}

/* === Private Functions === */

pub(crate) fn display(value: &Value) -> String {
    match &value.kind {
        Some(value::Kind::Number(value)) => value.to_string(),
        Some(value::Kind::Integer(value)) => value.to_string(),
        Some(value::Kind::UnsignedInteger(value)) => value.to_string(),
        Some(value::Kind::Text(value)) => value.clone(),
        Some(value::Kind::Boolean(value)) => value.to_string(),
        _ => String::new(),
    }
}

/* === Tests === */

/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Documents

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;

// Third Party Imports
use prost::Message;
use prost_reflect::{DynamicMessage, ReflectMessage};

// Local Imports
use crate::model::{Card, DataExpression, Document, Metadata, Section, card, data_expression, transform_expression};

/* === Constants === */

/// The most columns one layout divides its width into, as many as a section has.
pub const MAX_LAYOUT_COLUMNS: usize = 12;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Card {
    /// The cards this card arranges when it is a layout, else none.
    pub fn arranged(&self) -> &[Card] {
        match &self.body {
            Some(card::Body::Arrangement(layout)) => &layout.cards,
            _ => &[],
        }
    }

    /// This card, or every card its layout arranges, depth first.
    pub fn leaves(&self) -> Box<dyn Iterator<Item = &Card> + Send + '_> {
        match &self.body {
            Some(card::Body::Arrangement(layout)) => Box::new(layout.cards.iter().flat_map(Card::leaves)),
            _ => Box::new(std::iter::once(self)),
        }
    }
}

impl Section {
    /// The section's own cards, looking through its layouts, without its nested sections.
    pub fn leaf_cards(&self) -> impl Iterator<Item = &Card> {
        self.cards.iter().flat_map(Card::leaves)
    }
}

impl Document {
    pub fn validate(&self) -> Result<(), String> {
        validate_message(&self.transcode_to_dynamic())?;
        let mut pending = self.sections.iter().collect::<Vec<_>>();
        while let Some(section) = pending.pop() {
            validate_layouts(&section.cards)?;
            pending.extend(section.sections.iter());
        }
        for section in &self.sections {
            validate_repeat(section)?;
        }
        Ok(())
    }

    /// Refuses a Card Whose Declared Identity an Earlier Card Already Claims, Naming Both Cards' Sections.
    pub fn validate_card_identities(&self) -> Result<(), String> {
        let mut claimed = BTreeMap::new();
        let mut pending = self.sections.iter().rev().collect::<Vec<_>>();
        while let Some(section) = pending.pop() {
            let label = section.metadata.as_ref().map_or("", |metadata| metadata.label.as_str());
            for metadata in
                section.leaf_cards().filter_map(|card| card.metadata.as_ref()).filter(|metadata| !metadata.identifier.is_empty())
            {
                if let Some(first) = claimed.insert(metadata.identifier.as_str(), label) {
                    return Err(duplicate_card(metadata, first, label));
                }
            }
            pending.extend(section.sections.iter().rev());
        }
        Ok(())
    }
}

/* === Public Functions === */

/// Visits every card in `cards`, looking through layouts, depth first.
pub fn for_each_leaf_mut(cards: &mut [Card], visit: &mut impl FnMut(&mut Card)) {
    for card in cards {
        match &mut card.body {
            Some(card::Body::Arrangement(layout)) => for_each_leaf_mut(&mut layout.cards, visit),
            _ => visit(card),
        }
    }
}

/// Keeps the cards `keep` accepts, looking through layouts, and drops layouts left empty.
pub fn retain_leaves(cards: &mut Vec<Card>, keep: &mut impl FnMut(&Card) -> bool) {
    cards.retain_mut(|card| match &mut card.body {
        Some(card::Body::Arrangement(layout)) => {
            retain_leaves(&mut layout.cards, keep);
            !layout.cards.is_empty()
        }
        _ => keep(card),
    });
}

/// Names a Card That Shares Its Identity With an Earlier Card, by Title and Section, So Its Author Can Find Both.
pub fn duplicate_card(card: &Metadata, first_section: &str, section: &str) -> String {
    let title = if card.label.is_empty() { card.identifier.as_str() } else { card.label.as_str() };
    format!(
        "Give Card \"{title}\" in Section \"{section}\" a Distinct Title or ID: a Card in Section \"{first_section}\" Already Uses \"{}\"",
        card.identifier
    )
}

/* === Private Functions === */

fn validate_message(message: &DynamicMessage) -> Result<(), String> {
    if message.descriptor().full_name() == "dokime.model.v1.DataExpression" {
        return DataExpression::decode(message.encode_to_vec().as_slice()).map_err(|error| error.to_string())?.validate();
    }
    for (_, value) in message.fields() {
        match value {
            prost_reflect::Value::Message(child) => validate_message(child)?,
            prost_reflect::Value::List(children) => {
                for child in children {
                    if let prost_reflect::Value::Message(child) = child {
                        validate_message(child)?;
                    }
                }
            }
            _ => (),
        }
    }
    Ok(())
}

/// A layout has at most twelve columns of positive width, and a card spans no more columns than it has.
fn validate_layouts(cards: &[Card]) -> Result<(), String> {
    for card in cards {
        let Some(card::Body::Arrangement(layout)) = &card.body else { continue };
        let tracks = layout.widths.len().max(1);
        if tracks > MAX_LAYOUT_COLUMNS || layout.widths.contains(&0) {
            return Err(format!("Validate Layout: Give It 1 to {MAX_LAYOUT_COLUMNS} Columns, Each With a Positive Width"));
        }
        if layout.cards.iter().any(|child| child.layout.as_ref().is_some_and(|placement| placement.columns as usize > tracks)) {
            return Err(format!("Validate Layout: Span Each Card Across At Most Its {tracks} Columns"));
        }
        validate_layouts(&layout.cards)?;
    }
    Ok(())
}

fn validate_repeat(section: &Section) -> Result<(), String> {
    if let Some(repeat) = &section.repeat {
        let expressions = repeat
            .value
            .iter()
            .chain(repeat.order_by.iter())
            .chain(section.leaf_cards().flat_map(|card| card.filters.iter().filter_map(|filter| filter.expression.as_ref())));
        if expressions.into_iter().any(row_local) {
            let name = section.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
            return Err(format!("Validate Section '{name}': Remove Row-Local Transforms from Repeat Values, Ordering and Filters"));
        }
    }
    for child in &section.sections {
        validate_repeat(child)?;
    }
    Ok(())
}

fn row_local(expression: &DataExpression) -> bool {
    match expression.kind.as_ref() {
        Some(data_expression::Kind::Transform(transform)) => {
            matches!(transform.kind, Some(transform_expression::Kind::At(_) | transform_expression::Kind::TimeBetween(_)))
                || transform.input.as_deref().is_some_and(row_local)
        }
        Some(data_expression::Kind::Aggregate(aggregate)) => aggregate.input.as_deref().is_some_and(row_local),
        Some(data_expression::Kind::Arithmetic(_)) => expression.operands().any(row_local),
        _ => false,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Card, DocumentFilter, FieldReference, Metadata, SectionRepeat};

    #[test]
    fn card_identities_name_the_duplicate_and_both_sections() {
        let card = |label: &str| Card {
            metadata: Some(Metadata::new(label.to_lowercase(), label)),
            ..Default::default()
        };
        let mut document = Document {
            sections: vec![
                Section {
                    metadata: Some(Metadata::new("setup", "Setup")),
                    cards: vec![card("Summary"), Card::default()],
                    ..Default::default()
                },
                Section {
                    metadata: Some(Metadata::new("results", "Results")),
                    cards: vec![Card::default()],
                    sections: vec![Section {
                        metadata: Some(Metadata::new("point", "Point")),
                        cards: vec![card("Records")],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        document.validate_card_identities().unwrap();
        document.sections[1].sections[0].cards.push(card("Summary"));
        let error = document.validate_card_identities().unwrap_err();
        assert!(error.contains("\"Summary\" in Section \"Point\""), "{error}");
        assert!(error.contains("Section \"Setup\" Already Uses \"summary\""), "{error}");
    }

    #[test]
    fn repeat_refuses_row_local_values_ordering_and_filters() {
        let sampled = FieldReference::new("readings").field("value").at("status", None);
        let interval = DataExpression {
            kind: Some(data_expression::Kind::Record(FieldReference::new("status"))),
            ..Default::default()
        }
        .time_between("status");
        for expression in [sampled, interval] {
            for position in 0..3 {
                let mut section = Section {
                    metadata: Some(Metadata::new("events", "Events")),
                    repeat: Some(SectionRepeat::default()),
                    ..Default::default()
                };
                match position {
                    0 => section.repeat.as_mut().unwrap().value = Some(expression.clone()),
                    1 => section.repeat.as_mut().unwrap().order_by = Some(expression.clone().mean()),
                    _ => section.cards.push(Card {
                        filters: vec![DocumentFilter {
                            expression: Some(expression.clone()),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }),
                }
                let document = Document {
                    sections: vec![section],
                    ..Default::default()
                };
                assert!(document.validate().unwrap_err().contains("Section 'events'"));
            }
        }
    }
}

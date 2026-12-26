/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Suite

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::plugin::Template;
use crate::template::Composed;
use crate::{Metadata, exports};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A named group of templates; compose it with `..Suite::of::<T>()`.
pub struct Suite {
    pub identifier: String,
    pub label: String,
    pub description: String,
    pub tags: Vec<String>,
    pub parameter_groups: Vec<Metadata>,
    pub templates: Vec<Template>,
}

// A Suite Whose Templates Carry Their Qualified Identifiers.
pub(crate) struct Bound {
    pub(crate) definition: exports::Suite,
    pub(crate) templates: Vec<Composed>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Suite {
    pub fn of<T>() -> Self {
        Self {
            identifier: crate::authoring::code_name::<T>(true),
            label: crate::authoring::type_label::<T>(),
            description: String::new(),
            tags: Vec::new(),
            parameter_groups: Vec::new(),
            templates: Vec::new(),
        }
    }

    pub(crate) fn bind(self) -> Bound {
        let templates = self.templates.into_iter().map(|template| template.compose().bind(&self.identifier)).collect();
        Bound {
            definition: exports::Suite {
                metadata: Some(Metadata {
                    identifier: self.identifier,
                    label: self.label,
                    description: self.description,
                    ..Default::default()
                }),
                tags: self.tags,
                parameter_groups: self.parameter_groups,
                ..Default::default()
            },
            templates,
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

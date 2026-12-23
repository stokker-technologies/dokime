/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// What a Stream or Record Declares About Its Fields

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::{DeriveInput, Type, Visibility};

// Local Imports
use crate::message::Kind;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Field's Name, Label and Unit, and How a Window of Rows Encodes It as a Column.
pub struct Described {
    pub ident: Ident,
    pub visibility: Visibility,
    pub name: String,
    pub label: String,
    pub unit: String,
    /// The Type of a Present Value: an Optional Field Holds What Its Option Does.
    pub value: Type,
    pub column: TokenStream,
}

#[derive(Default)]
pub struct Declaration {
    pub identifier: Option<String>,
    pub label: Option<String>,
    pub fields: Vec<Described>,
}

/* === Enums === */

/// How a Field Holds Its Value, Which Decides the Layout of Its Column.
pub enum Shape {
    Packed,
    Single,
    Optional,
    OptionalMessage,
    Repeated,
}

/* === Traits === */

/* === Implementations === */

impl Declaration {
    /// The Row's Declaration, and One Function per Field Naming It in Documents, as in `Rail::voltage()`.
    pub fn expand(&self, input: &DeriveInput, sdk: &TokenStream, kind: Kind) -> TokenStream {
        let name = &input.ident;
        let optional = |value: &Option<String>| value.as_ref().map_or_else(|| quote!(None), |value| quote!(Some(#value)));
        let (identifier, label) = (optional(&self.identifier), optional(&self.label));
        let fields = self
            .fields
            .iter()
            .map(|Described { name, label, unit, .. }| quote!(#sdk::RowField { identifier: #name, label: #label, unit: #unit }));
        let record = kind == Kind::Record;
        let declared = match kind {
            Kind::Message => return TokenStream::new(),
            Kind::Record => quote!(impl #sdk::Record for #name {}),
            Kind::Stream => {
                let columns = self.fields.iter().map(|field| &field.column);
                quote! {
                    impl #sdk::Stream for #name {
                        #[allow(unused_variables)]
                        fn columns(rows: &[Self], buf: &mut Vec<u8>) { #(#columns)* }
                    }
                }
            }
        };
        let accessors = self.fields.iter().map(
            |Described {
                 ident,
                 visibility,
                 name,
                 label,
                 unit,
                 value,
                 ..
             }| {
                let doc = if unit.is_empty() { label.clone() } else { format!("{label} [{unit}]") };
                quote! {
                    #[doc = #doc]
                    #[allow(dead_code)]
                    #visibility fn #ident() -> #sdk::templates::FieldExpression<#value> { <Self as #sdk::Row>::reference(#name) }
                }
            },
        );
        quote! {
            impl #sdk::Row for #name {
                const IDENTIFIER: Option<&'static str> = #identifier;
                const LABEL: Option<&'static str> = #label;
                const FIELDS: &'static [#sdk::RowField] = &[#(#fields),*];
                const RECORD: bool = #record;
            }
            #declared
            impl #name { #(#accessors)* }
        }
    }
}

/* === Public Functions === */

/// Encode One Field of Every Row in `rows` as a Column, in the Layout the Library Derives From the Row.
pub fn column(sdk: &TokenStream, encoding: &TokenStream, ident: &Ident, tag: u32, shape: Shape) -> TokenStream {
    match shape {
        // The Library Refuses to Sample Such a Row in Windows; a Producer May Still Publish It.
        Shape::Repeated => TokenStream::new(),
        Shape::Packed => quote! {
            #encoding::encode_packed(#tag, &rows.iter().map(|row| row.#ident).collect::<Vec<_>>(), buf);
        },
        Shape::Single => quote!(for row in rows { #encoding::encode(#tag, &row.#ident, buf); }),
        // An Absent Value Keeps Its Place as an Element Without One.
        Shape::Optional => quote! {
            for row in rows {
                let mut element = Vec::<u8>::new();
                if let Some(value) = &row.#ident { #encoding::encode(1, value, &mut element); }
                #sdk::encoding::bytes::encode(#tag, &element, buf);
            }
        },
        Shape::OptionalMessage => quote! {
            for row in rows {
                match &row.#ident {
                    Some(value) => #encoding::encode(#tag, value, buf),
                    None => #sdk::encoding::bytes::encode(#tag, &Vec::<u8>::new(), buf),
                }
            }
        },
    }
}

/* === Private Functions === */

/* === Tests === */

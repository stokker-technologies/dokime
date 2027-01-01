/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Template Parameters From a Struct

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::meta::ParseNestedMeta;
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Expr, Field, Fields, Type};

// Local Imports
use crate::syntax::{described, inner, sdk_path, text, type_name};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What a Parameter's Attributes State; Values Stay the Expressions Their Author Wrote.
#[derive(Default)]
struct Stated {
    flatten: bool,
    label: Option<String>,
    unit: String,
    default: Option<Expr>,
    sweep: Option<Expr>,
    choices: Vec<Expr>,
    min: Option<Expr>,
    max: Option<Expr>,
    min_items: Option<Expr>,
    max_items: Option<Expr>,
    media_types: Vec<Expr>,
    required: bool,
}

/// What a Form States About Itself.
#[derive(Default)]
struct Form {
    identifier: Option<String>,
    label: Option<String>,
    description: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Stated {
    fn parse(field: &Field) -> syn::Result<Self> {
        let mut stated = Self::default();
        for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("dokime")) {
            attr.parse_nested_meta(|meta| stated.attribute(&meta))?;
        }
        if let (Some(default), Some(_)) = (&stated.default, &stated.sweep) {
            return Err(syn::Error::new_spanned(default, "State a default or a sweep, Not Both"));
        }
        Ok(stated)
    }

    fn attribute(&mut self, meta: &ParseNestedMeta<'_>) -> syn::Result<()> {
        let name = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
        match name.as_str() {
            "flatten" => self.flatten = true,
            "label" => self.label = Some(text(meta)?),
            "unit" => self.unit = text(meta)?,
            "default" => self.default = Some(meta.value()?.parse()?),
            "sweep" => self.sweep = Some(meta.value()?.parse()?),
            "choices" => self.choices = elements(meta.value()?.parse()?)?,
            "min" => self.min = Some(meta.value()?.parse()?),
            "max" => self.max = Some(meta.value()?.parse()?),
            "min_items" => self.min_items = Some(meta.value()?.parse()?),
            "max_items" => self.max_items = Some(meta.value()?.parse()?),
            "required" => self.required = true,
            "media_types" => self.media_types = elements(meta.value()?.parse()?)?,
            _ => {
                return Err(meta.error(
                    "Expected label, unit, default, sweep, choices, min, max, min_items, max_items, media_types, required or flatten",
                ));
            }
        }
        Ok(())
    }
}

/* === Public Functions === */

/// Implements `Parameters`, and `Default` for a Struct Whose Every Parameter Has a Default or Is Optional.
pub fn expand(input: &DeriveInput) -> syn::Result<TokenStream> {
    if let Some(attr) = input.attrs.iter().find(|attr| attr.path().is_ident("dokime")) {
        return Err(syn::Error::new_spanned(attr, "Remove This Attribute: Only a Parameter's Own Field Takes One"));
    }
    fields(input, false)
}

/// Implements `Prompt` Beside What a Parameters Struct Gets.
pub fn prompt(input: &DeriveInput) -> syn::Result<TokenStream> {
    let (name, sdk) = (&input.ident, sdk_path(input)?);
    let mut form = Form::default();
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("dokime")) {
        attr.parse_nested_meta(|meta| {
            match meta.path.get_ident().map(ToString::to_string).unwrap_or_default().as_str() {
                "identifier" => form.identifier = Some(text(&meta)?),
                "label" => form.label = Some(text(&meta)?),
                "description" => form.description = text(&meta)?,
                _ => return Err(meta.error("Expected identifier, label or description")),
            }
            Ok(())
        })?;
    }
    let label = form
        .label
        .filter(|label| !label.trim().is_empty())
        .ok_or_else(|| syn::Error::new_spanned(name, format!("Give {name} a Label, as in #[dokime(label = \"Charger Inspection\")]")))?;
    let identifier = form.identifier.map_or_else(|| quote!(None), |identifier| quote!(Some(#identifier)));
    let (declared, description) = (fields(input, true)?, form.description);
    Ok(quote! {
        #declared
        impl #sdk::Prompt for #name {
            const IDENTIFIER: Option<&'static str> = #identifier;
            const LABEL: &'static str = #label;
            const DESCRIPTION: &'static str = #description;
        }
    })
}

/* === Private Functions === */

fn fields(input: &DeriveInput, form: bool) -> syn::Result<TokenStream> {
    let (name, sdk) = (&input.ident, sdk_path(input)?);
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(input, "Parameters Require a Struct"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(input, "Parameters Require Named Fields"));
    };
    let (mut declared, mut read, mut write, mut accessors) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut defaults = Some(Vec::new());
    for field in &fields.named {
        let (ident, ty) = (field.ident.as_ref().unwrap(), &field.ty);
        let stated = Stated::parse(field)?;
        if form && (stated.sweep.is_some() || !stated.media_types.is_empty()) {
            return Err(syn::Error::new_spanned(field, "Ask for One Value: a Form Takes No sweep or media_types"));
        }
        if stated.required && (!form || inner(ty, "Option").is_none()) {
            return Err(syn::Error::new_spanned(field, "State required on a Form's Option Field, Which Opens Blank and Must Be Answered"));
        }
        if stated.flatten {
            declared.push(quote!(declared.extend(<#ty as #sdk::Parameters>::declare());));
            read.push(quote!(#ident: <#ty as #sdk::Parameters>::read(values)?));
            write.push(quote!(<#ty as #sdk::Parameters>::write(self.#ident, values);));
            defaults = None;
            continue;
        }
        let identifier = ident.to_string().trim_start_matches("r#").to_owned();
        let label = stated.label.as_ref().filter(|label| !label.trim().is_empty()).ok_or_else(|| {
            let example = "#[dokime(label = \"Nominal Voltage\", unit = \"V\")]";
            syn::Error::new_spanned(field, format!("Give {identifier} a Label, as in {example}"))
        })?;
        declared.push(declaration(&sdk, ty, &identifier, label, &stated)?);
        // A Document Names a Parameter as It Names a Row's Field; a Form's Answers Are Not in the Case.
        if !form {
            let (visibility, doc) = (&field.vis, described(label, &stated.unit));
            accessors.push(quote! {
                #[doc = #doc]
                #[allow(dead_code)]
                #visibility fn #ident() -> #sdk::DataExpression { #sdk::encoding::parameters::reference(#identifier) }
            });
        }
        read.push(quote!(#ident: #sdk::encoding::parameters::read(values, #identifier)?));
        write.push(quote!(values.insert(#identifier.into(), <#ty as #sdk::ParameterType>::write(self.#ident));));
        let default = match (&stated.default, inner(ty, "Option")) {
            (Some(default), Some(ty)) => value(ty, default).map(|value| Some(quote!(Some(#value))))?,
            (Some(default), None) => Some(value(ty, default)?),
            (None, Some(_)) if stated.sweep.is_none() => Some(quote!(None)),
            _ => None,
        };
        defaults = defaults.zip(default).map(|(mut defaults, default)| {
            defaults.push(quote!(#ident: #default));
            defaults
        });
    }
    let default = defaults.map(|defaults| {
        quote! {
            impl ::core::default::Default for #name {
                fn default() -> Self { Self { #(#defaults),* } }
            }
        }
    });
    Ok(quote! {
        impl #sdk::Parameters for #name {
            fn declare() -> Vec<#sdk::Parameter> {
                let mut declared = Vec::new();
                #(#declared)*
                declared
            }
            fn read(values: &::std::collections::HashMap<String, #sdk::Value>) -> #sdk::Result<Self> {
                Ok(Self { #(#read),* })
            }
            fn write(self, values: &mut ::std::collections::HashMap<String, #sdk::Value>) { #(#write)* }
        }
        #default
        impl #name { #(#accessors)* }
    })
}

fn declaration(sdk: &TokenStream, ty: &Type, identifier: &str, label: &str, stated: &Stated) -> syn::Result<TokenStream> {
    let unit = &stated.unit;
    let required = stated.required.then(|| quote!(required: true,));
    // An Optional Parameter's Default, Sweep and Choices Are Values of the Type It Wraps, a List's Choices of Its Elements.
    let plain = inner(ty, "Option").unwrap_or(ty);
    let element = inner(plain, "Vec").unwrap_or(plain);
    let bound = |bound: &Option<Expr>| bound.as_ref().map_or_else(|| quote!(None), |bound| quote!(Some((#bound) as f64)));
    let count = |count: &Option<Expr>| count.as_ref().map_or_else(|| quote!(None), |count| quote!(Some(#count)));
    let (min, max) = (bound(&stated.min), bound(&stated.max));
    let (min_items, max_items) = (count(&stated.min_items), count(&stated.max_items));
    let choices = stated.choices.iter().map(|choice| value(element, choice)).collect::<syn::Result<Vec<_>>>()?;
    let media_types = &stated.media_types;
    let (expression, expansion) = match (&stated.default, &stated.sweep) {
        (Some(default), _) => {
            let default = value(plain, default)?;
            (quote!(#sdk::encoding::parameters::stated(#default)), quote!(None))
        }
        (None, Some(sweep)) => {
            let values = elements(sweep.clone())?.iter().map(|item| value(plain, item)).collect::<syn::Result<Vec<_>>>()?;
            (quote!(#sdk::encoding::parameters::swept::<#plain>(vec![#(#values),*])), quote!(#sdk::encoding::parameters::combined()))
        }
        (None, None) => (quote!(None), quote!(None)),
    };
    Ok(quote! {
        declared.push(#sdk::Parameter {
            unit: #unit.into(),
            min: #min,
            max: #max,
            min_items: #min_items,
            max_items: #max_items,
            choices: vec![#(<#element as #sdk::ParameterType>::write(#choices)),*],
            media_types: vec![#(#media_types.into()),*],
            expression: #expression,
            expansion: #expansion,
            #required
            ..#sdk::encoding::parameters::parameter::<#ty>(#identifier, #label)
        });
    })
}

/// An Attribute's Expression as a Value of the Parameter's Own Type, So the Compiler Checks It.
fn value(ty: &Type, expression: &Expr) -> syn::Result<TokenStream> {
    if let Some(element) = inner(ty, "Vec") {
        let values = elements(expression.clone())?.iter().map(|item| value(element, item)).collect::<syn::Result<Vec<_>>>()?;
        return Ok(quote!(vec![#(#values),*]));
    }
    Ok(match type_name(ty).as_deref() {
        Some("String") => quote!(::std::string::String::from(#expression)),
        Some("File") => quote!(<#ty>::asset(#expression)),
        _ => quote!({ let value: #ty = #expression; value }),
    })
}

/// The Values of a Bracketed List, as in `sweep = [12.0, 24.0]`.
fn elements(expression: Expr) -> syn::Result<Vec<Expr>> {
    match expression {
        Expr::Array(array) => Ok(array.elems.into_iter().collect()),
        other => Err(syn::Error::new(other.span(), format!("Write a List, as in [{}]", other.to_token_stream()))),
    }
}

/* === Tests === */

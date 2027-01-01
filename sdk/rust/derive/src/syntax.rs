/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Attribute and Type Syntax Every Derive Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::TokenStream;
use quote::quote;
use syn::meta::ParseNestedMeta;
use syn::{DeriveInput, GenericArgument, PathArguments, Type};

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Path of the SDK in the Deriving Crate, Under Whatever Name It Depends on It.
pub fn sdk_path(input: &DeriveInput) -> syn::Result<TokenStream> {
    match crate_name("dokime") {
        Ok(FoundCrate::Itself) => Ok(quote!(::dokime)),
        Ok(FoundCrate::Name(name)) => {
            let name = quote::format_ident!("{}", name.replace('-', "_"));
            Ok(quote!(::#name))
        }
        Err(_) => Err(syn::Error::new_spanned(input, "Derive Declaration: Depend on the Dokime SDK")),
    }
}

/// The String an Attribute States, as in `label = "Output Voltage"`.
pub fn text(meta: &ParseNestedMeta<'_>) -> syn::Result<String> {
    Ok(meta.value()?.parse::<syn::LitStr>()?.value())
}

/// What the Function Naming a Field or Parameter Says It Is.
pub fn described(label: &str, unit: &str) -> String {
    if unit.is_empty() { label.to_owned() } else { format!("{label} [{unit}]") }
}

/// The Last Segment of a Type's Path, Such as `String`.
pub fn type_name(ty: &Type) -> Option<String> {
    let Type::Path(path) = ty else {
        return None;
    };
    path.path.segments.last().map(|segment| segment.ident.to_string())
}

/// The First Argument of `container<..>`, When a Type Is One.
pub fn inner<'a>(ty: &'a Type, container: &str) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != container {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    match arguments.args.first()? {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    }
}

/* === Private Functions === */

/* === Tests === */

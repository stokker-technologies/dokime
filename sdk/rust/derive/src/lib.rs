/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Data-Only Protobuf Derives, Adapted from the Pinned Harmos SDK (Apache-2.0).

/* === Modules === */

mod message;
mod parameters;
mod rows;
mod syntax;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use proc_macro::TokenStream;
use syn::{DeriveInput, parse_macro_input};

// Local Imports
use crate::message::Kind;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// A Protobuf Message From a Struct, for Operation Requests and Replies.
#[proc_macro_derive(Message, attributes(dokime))]
pub fn message(input: TokenStream) -> TokenStream {
    expand(&parse_macro_input!(input as DeriveInput), Kind::Message)
}

/// A Stream From a Struct: Every Field States Its Label, and Its Unit When It Has One.
///
/// `Rail::voltage()` then names the field in documents and `Rail::stream()` the stream. The identifier and label come
/// from the struct's name unless `#[dokime(identifier = "...", label = "...")]` states them.
#[proc_macro_derive(Stream, attributes(dokime))]
pub fn stream(input: TokenStream) -> TokenStream {
    expand(&parse_macro_input!(input as DeriveInput), Kind::Stream)
}

/// A Record From a Struct, Declared Like a Stream; `LoadPoint::record()` Names It.
#[proc_macro_derive(Record, attributes(dokime))]
pub fn record(input: TokenStream) -> TokenStream {
    expand(&parse_macro_input!(input as DeriveInput), Kind::Record)
}

/// A Template's Parameters From a Struct: Every Field States Its Label, and What Else Limits or Fills It.
///
/// `#[dokime(label = "Nominal Voltage", unit = "V", default = 12.0, min = 0, max = 60)]` also takes `sweep = [12.0, 24.0]`
/// instead of a default, `choices`, `min_items`, `max_items` and a `File`'s `media_types`. A type of `Option<_>` makes a
/// parameter optional, and `#[dokime(flatten)]` adds the parameters of another such struct.
#[proc_macro_derive(Parameters, attributes(dokime))]
pub fn parameters(input: TokenStream) -> TokenStream {
    parameters::expand(&parse_macro_input!(input as DeriveInput)).unwrap_or_else(syn::Error::into_compile_error).into()
}

/// A Form for the Operator From a Struct, Declared Like Parameters and Asked With `ctx.prompt`.
///
/// `#[dokime(label = "Charger Inspection", description = "...")]` on the struct says what the form asks. A field opens
/// with the value it is given; an `Option<_>` field may stay blank, unless `#[dokime(required)]` makes the operator answer it.
#[proc_macro_derive(Prompt, attributes(dokime))]
pub fn prompt(input: TokenStream) -> TokenStream {
    parameters::prompt(&parse_macro_input!(input as DeriveInput)).unwrap_or_else(syn::Error::into_compile_error).into()
}

/* === Private Functions === */

fn expand(input: &DeriveInput, kind: Kind) -> TokenStream {
    message::expand(input, kind).unwrap_or_else(syn::Error::into_compile_error).into()
}

/* === Tests === */

/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Protobuf Messages, Adapted from the Pinned Harmos SDK (Apache-2.0)

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeSet;

// Third Party Imports
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields};

// Local Imports
use crate::rows::{Declaration, Described, Shape, column};
use crate::syntax::{inner, sdk_path, text, type_name};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/// What a Derived Message Is Declared As.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Message,
    Stream,
    Record,
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Implements the Protobuf Message a Struct Describes; `kind` Adds What a Stream or Record Declares About It.
pub fn expand(input: &DeriveInput, kind: Kind) -> syn::Result<TokenStream> {
    let name = &input.ident;
    let sdk = sdk_path(input)?;
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(input, "Message Cannot Have Generic Parameters"));
    }
    let mut package = "dokime.user".to_owned();
    let mut file = None;
    let mut protobuf_name = name.to_string();
    let mut declaration = Declaration::default();
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("dokime")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("package") {
                package = text(&meta)?;
            } else if meta.path.is_ident("name") {
                protobuf_name = text(&meta)?;
            } else if meta.path.is_ident("file") {
                file = Some(text(&meta)?);
            } else if kind != Kind::Message && meta.path.is_ident("identifier") {
                declaration.identifier = Some(text(&meta)?);
            } else if kind != Kind::Message && meta.path.is_ident("label") {
                declaration.label = Some(text(&meta)?);
            } else if kind == Kind::Message {
                return Err(meta.error("Expected package, name or file"));
            } else {
                return Err(meta.error("Expected identifier, label, package, name or file"));
            }
            Ok(())
        })?;
    }
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(input, "Message Requires a Struct"));
    };
    let fields = match &data.fields {
        Fields::Named(fields) => fields.named.iter().collect::<Vec<_>>(),
        Fields::Unit => Vec::new(),
        _ => return Err(syn::Error::new_spanned(input, "Message Requires Named Fields")),
    };
    let file = file.unwrap_or_else(|| format!("{}/{}.proto", package.replace('.', "/"), name));
    let full_name = format!("{package}.{protobuf_name}");
    let message_name = protobuf_name;
    let mut encodes = Vec::new();
    let mut merges = Vec::new();
    let mut lengths = Vec::new();
    let mut descriptors = Vec::new();
    let mut defaults = Vec::new();
    let mut dependencies = Vec::new();
    let mut tags = BTreeSet::new();
    let mut oneofs = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let ident = field.ident.as_ref().unwrap();
        let field_name = ident.to_string().trim_start_matches("r#").to_owned();
        let mut tag = index as u32 + 1;
        let mut described = (None, String::new());
        for attr in field.attrs.iter().filter(|attr| attr.path().is_ident("dokime")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("tag") {
                    tag = meta.value()?.parse::<syn::LitInt>()?.base10_parse()?;
                } else if kind != Kind::Message && meta.path.is_ident("label") {
                    described.0 = Some(text(&meta)?);
                } else if kind != Kind::Message && meta.path.is_ident("unit") {
                    described.1 = text(&meta)?;
                } else {
                    return Err(meta.error(if kind == Kind::Message { "Expected tag" } else { "Expected label, unit or tag" }));
                }
                Ok(())
            })?;
        }
        if tag == 0 || tag > 536_870_911 || (19_000..=19_999).contains(&tag) || !tags.insert(tag) {
            return Err(syn::Error::new_spanned(field, "Invalid or Duplicate Protobuf Tag"));
        }
        let mut ty = &field.ty;
        let optional = inner(ty, "Option").is_some();
        if optional {
            ty = inner(ty, "Option").unwrap();
        }
        let bytes = inner(ty, "Vec").is_some_and(|ty| type_name(ty).as_deref() == Some("u8"));
        let repeated = !bytes && inner(ty, "Vec").is_some();
        if repeated {
            ty = inner(ty, "Vec").unwrap();
        }
        if optional && repeated {
            return Err(syn::Error::new_spanned(field, "Optional Repeated Fields Are Not Protobuf"));
        }
        let scalar = match type_name(ty).as_deref() {
            Some("f64") => Some(("double", 1)),
            Some("f32") => Some(("float", 2)),
            Some("i64") => Some(("int64", 3)),
            Some("u64") => Some(("uint64", 4)),
            Some("i32") => Some(("int32", 5)),
            Some("bool") => Some(("bool", 8)),
            Some("String") => Some(("string", 9)),
            Some("u32") => Some(("uint32", 13)),
            Some("Vec") if bytes => Some(("bytes", 12)),
            _ => None,
        };
        let (module, wire) = scalar.unwrap_or(("message", 11));
        let module = syn::Ident::new(module, ident.span());
        let encoding = quote!(#sdk::encoding::#module);
        let type_name = if scalar.is_none() {
            dependencies.push(quote! {
                <#ty as #sdk::encoding::contract::Message>::register(types);
                let type_name = <#ty as #sdk::encoding::contract::Message>::name();
                let dependency = types.file.iter().find(|file| {
                    file.message_type.iter().any(|message| format!("{}.{}", file.package.as_deref().unwrap_or(""), message.name.as_deref().unwrap_or("")) == type_name)
                }).and_then(|file| file.name.clone());
                if let Some(dependency) = dependency.filter(|dependency| dependency != #file) {
                    let current = types.file.iter_mut().find(|file| file.name.as_deref() == Some(#file)).expect("Registered Message File");
                    if !current.dependency.contains(&dependency) { current.dependency.push(dependency); }
                }
            });
            quote!(Some(format!(".{}", <#ty as #sdk::encoding::contract::Message>::name())))
        } else {
            quote!(None)
        };
        // Proto3 Packs Repeated Numeric Fields; Interval Window Columns Rely on It.
        let packed = repeated && scalar.is_some_and(|(_, wire)| wire != 9 && wire != 12);
        let (encode, merge, length) = if packed {
            (
                quote!(#encoding::encode_packed(#tag, &self.#ident, buf);),
                quote!(#encoding::merge_repeated(wire_type, &mut self.#ident, buf, ctx)),
                quote!(#encoding::encoded_len_packed(#tag, &self.#ident)),
            )
        } else if repeated {
            (
                quote!(#encoding::encode_repeated(#tag, &self.#ident, buf);),
                quote!(#encoding::merge_repeated(wire_type, &mut self.#ident, buf, ctx)),
                quote!(#encoding::encoded_len_repeated(#tag, &self.#ident)),
            )
        } else if optional {
            (
                quote!(if let Some(value) = &self.#ident { #encoding::encode(#tag, value, buf); }),
                quote!(#encoding::merge(wire_type, self.#ident.get_or_insert_with(Default::default), buf, ctx)),
                quote!(self.#ident.as_ref().map_or(0, |value| #encoding::encoded_len(#tag, value))),
            )
        } else if scalar.is_none() {
            (
                quote!(#encoding::encode(#tag, &self.#ident, buf);),
                quote!(#encoding::merge(wire_type, &mut self.#ident, buf, ctx)),
                quote!(#encoding::encoded_len(#tag, &self.#ident)),
            )
        } else {
            let default = if bytes || wire == 9 {
                quote!(!self.#ident.is_empty())
            } else {
                quote!(self.#ident != <#ty as ::core::default::Default>::default())
            };
            (
                quote!(if #default { #encoding::encode(#tag, &self.#ident, buf); }),
                quote!(#encoding::merge(wire_type, &mut self.#ident, buf, ctx)),
                quote!(if #default { #encoding::encoded_len(#tag, &self.#ident) } else { 0 }),
            )
        };
        if kind != Kind::Message {
            let label = described.0.filter(|label| !label.trim().is_empty()).ok_or_else(|| {
                syn::Error::new_spanned(
                    field,
                    format!("Give {field_name} a Label, as in #[dokime(label = \"Output Voltage\", unit = \"V\")]"),
                )
            })?;
            let numeric = scalar.is_some_and(|(_, wire)| wire != 9 && wire != 12);
            let shape = match (repeated, optional) {
                (true, _) => Shape::Repeated,
                (_, true) if scalar.is_none() => Shape::OptionalMessage,
                (_, true) => Shape::Optional,
                _ if numeric => Shape::Packed,
                _ => Shape::Single,
            };
            declaration.fields.push(Described {
                ident: ident.clone(),
                visibility: field.vis.clone(),
                name: field_name.clone(),
                label,
                unit: described.1,
                value: inner(&field.ty, "Option").unwrap_or(&field.ty).clone(),
                column: column(&sdk, &encoding, ident, tag, shape),
            });
        }
        let label = if repeated { 3 } else { 1 };
        let (proto3_optional, oneof_index) = if optional && scalar.is_some() {
            let index = oneofs.len() as i32;
            let oneof_name = format!("_{field_name}");
            oneofs.push(quote!(#sdk::encoding::OneofDescriptorProto { name: Some(#oneof_name.into()), ..Default::default() }));
            (quote!(Some(true)), quote!(Some(#index)))
        } else {
            (quote!(None), quote!(None))
        };
        descriptors.push((
            tag,
            quote!(#sdk::encoding::FieldDescriptorProto {
                name: Some(#field_name.into()), number: Some(#tag as i32), label: Some(#label), r#type: Some(#wire),
                type_name: #type_name, proto3_optional: #proto3_optional, oneof_index: #oneof_index, ..Default::default()
            }),
        ));
        encodes.push((tag, encode));
        merges.push(quote!(#tag => #merge,));
        lengths.push(length);
        defaults.push(quote!(#ident: Default::default()));
    }
    encodes.sort_by_key(|(tag, _)| *tag);
    descriptors.sort_by_key(|(tag, _)| *tag);
    let encodes = encodes.iter().map(|(_, code)| code);
    let descriptors = descriptors.iter().map(|(_, code)| code);
    let declared = declaration.expand(input, &sdk, kind);
    Ok(quote! {
        #declared
        impl Default for #name { fn default() -> Self { Self { #(#defaults,)* } } }
        impl #sdk::encoding::Message for #name {
            fn encode_raw(&self, buf: &mut impl #sdk::encoding::BufMut) { #(#encodes)* }
            fn merge_field(&mut self, tag: u32, wire_type: #sdk::encoding::WireType, buf: &mut impl #sdk::encoding::Buf,
                ctx: #sdk::encoding::DecodeContext) -> ::core::result::Result<(), #sdk::encoding::DecodeError> {
                match tag { #(#merges)* _ => #sdk::encoding::skip_field(wire_type, tag, buf, ctx) }
            }
            fn encoded_len(&self) -> usize { 0 #(+ #lengths)* }
            fn clear(&mut self) { *self = Default::default(); }
        }
        impl #sdk::Message for #name {}
        impl #sdk::encoding::contract::Message for #name {
            fn name() -> String { #full_name.into() }
            fn types() -> #sdk::encoding::FileDescriptorSet {
                let mut types = #sdk::encoding::FileDescriptorSet::default();
                <Self as #sdk::encoding::contract::Message>::register(&mut types);
                types
            }
            fn register(types: &mut #sdk::encoding::FileDescriptorSet) {
                let registered = types.file.iter().any(|file| file.package.as_deref() == Some(#package)
                    && file.message_type.iter().any(|message| message.name.as_deref() == Some(#message_name)));
                let own = #sdk::encoding::FileDescriptorSet { file: vec![#sdk::encoding::FileDescriptorProto {
                    name: Some(#file.into()), package: Some(#package.into()), syntax: Some("proto3".into()),
                    message_type: vec![#sdk::encoding::DescriptorProto {
                        name: Some(#message_name.into()), field: vec![#(#descriptors,)*], oneof_decl: vec![#(#oneofs,)*], ..Default::default()
                    }], ..Default::default()
                }] };
                #sdk::encoding::merge_descriptor_types(types, own);
                if registered { return; }
                #(#dependencies)*
            }
        }
    })
}

/* === Private Functions === */

/* === Tests === */

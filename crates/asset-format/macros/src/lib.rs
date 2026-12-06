//! The `Tagged` derive of `concerto-asset-format`.
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::{format_ident, quote};
use syn::{parse_macro_input, Data, DeriveInput, Fields, LitStr};

/// Derives serde's `Serialize` and `Deserialize` over the tagged form.
///
/// A struct with named fields is stored as its fields by name, and an enum as
/// its variant by name with that variant's fields. A stored field the type no
/// longer declares is skipped. A declared field that is not stored is an
/// error unless it carries one of:
///
/// - `#[tagged(default)]`: take the field type's `Default`;
/// - `#[tagged(default = "path")]`: take `path()`;
/// - `#[tagged(deprecated)]`: read when stored, never written, defaulted otherwise;
/// - `#[tagged(skip)]`: never read or written, always the type's `Default`.
///
/// `#[tagged(alias = "old")]` on a field or a variant also reads what was
/// stored under `old`.
#[proc_macro_derive(Tagged, attributes(tagged))]
pub fn tagged(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(&input)
        .unwrap_or_else(|error| error.to_compile_error())
        .into()
}

enum Missing {
    Error,
    Default,
    Path(syn::Path),
}

struct Tags {
    aliases: Vec<String>,
    missing: Missing,
    deprecated: bool,
    skip: bool,
}

impl Tags {
    fn parse(attrs: &[syn::Attribute]) -> syn::Result<Self> {
        let mut tags = Tags {
            aliases: Vec::new(),
            missing: Missing::Error,
            deprecated: false,
            skip: false,
        };
        for attr in attrs.iter().filter(|attr| attr.path().is_ident("tagged")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("alias") {
                    tags.aliases.push(meta.value()?.parse::<LitStr>()?.value());
                } else if meta.path.is_ident("default") {
                    tags.missing = match meta.input.peek(syn::Token![=]) {
                        true => Missing::Path(meta.value()?.parse::<LitStr>()?.parse()?),
                        false => Missing::Default,
                    };
                } else if meta.path.is_ident("deprecated") {
                    tags.deprecated = true;
                } else if meta.path.is_ident("skip") {
                    tags.skip = true;
                } else {
                    return Err(meta.error(
                        "expected alias = \"..\", default, default = \"path\", deprecated or skip",
                    ));
                }
                Ok(())
            })?;
        }
        Ok(tags)
    }

    fn names(&self, name: &str) -> Tokens {
        let aliases = &self.aliases;
        quote! { &[#name, #(#aliases),*] }
    }
}

struct TaggedField {
    name: String,
    tags: Tags,
}

impl TaggedField {
    fn all(fields: &Fields) -> syn::Result<Vec<Self>> {
        fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                Ok(Self {
                    name: field
                        .ident
                        .as_ref()
                        .map_or_else(|| index.to_string(), |ident| ident.to_string()),
                    tags: Tags::parse(&field.attrs)?,
                })
            })
            .collect()
    }

    fn written(&self) -> bool {
        !self.tags.skip && !self.tags.deprecated
    }

    fn read(&self) -> Tokens {
        let names = self.tags.names(&self.name);
        if self.tags.skip {
            return quote! { ::core::default::Default::default() };
        }
        match &self.tags.missing {
            Missing::Path(path) => quote! { fields.or_else(#names, #path)? },
            Missing::Default => {
                quote! { fields.or_else(#names, ::core::default::Default::default)? }
            }
            Missing::Error if self.tags.deprecated => {
                quote! { fields.or_else(#names, ::core::default::Default::default)? }
            }
            Missing::Error => quote! { fields.required(#names)? },
        }
    }
}

fn expand(input: &DeriveInput) -> syn::Result<Tokens> {
    let root = quote! { ::concerto_asset_format::tagged };
    let name = &input.ident;
    let owner = name.to_string();
    let (write, read) = match &input.data {
        Data::Struct(data) => {
            let Fields::Named(named) = &data.fields else {
                return Err(syn::Error::new_spanned(
                    name,
                    "Tagged needs a struct with named fields; a tuple struct stays on serde's derives",
                ));
            };
            let fields = TaggedField::all(&data.fields)?;
            let idents: Vec<_> = named.named.iter().map(|field| &field.ident).collect();
            let writes = fields
                .iter()
                .zip(&idents)
                .filter(|(field, _)| field.written())
                .map(|(field, ident)| {
                    let field_name = &field.name;
                    quote! { .field(#field_name, &self.#ident) }
                });
            let reads = fields.iter().zip(&idents).map(|(field, ident)| {
                let read = field.read();
                quote! { #ident: #read }
            });
            (
                quote! {
                    #root::FieldWriter::new(#owner) #(#writes)* .finish(serializer)
                },
                quote! {
                    let fields = #root::FieldReader::read(#owner, deserializer)?;
                    (|| -> ::core::result::Result<Self, #root::TaggedError> {
                        ::core::result::Result::Ok(Self { #(#reads),* })
                    })()
                },
            )
        }
        Data::Enum(data) => {
            let mut write_arms = Vec::new();
            let mut read_arms = Vec::new();
            for variant in &data.variants {
                let ident = &variant.ident;
                let variant_name = ident.to_string();
                let tags = Tags::parse(&variant.attrs)?;
                let aliases = &tags.aliases;
                let fields = TaggedField::all(&variant.fields)?;
                let bindings: Vec<_> = (0..fields.len())
                    .map(|index| format_ident!("field_{index}"))
                    .collect();
                let writes = fields
                    .iter()
                    .zip(&bindings)
                    .filter(|(field, _)| field.written())
                    .map(|(field, binding)| {
                        let field_name = &field.name;
                        quote! { .field(#field_name, #binding) }
                    });
                let reads = fields.iter().map(|field| field.read());
                let (pattern, build) = match &variant.fields {
                    Fields::Unit => (quote! {}, quote! {}),
                    Fields::Unnamed(_) => {
                        (quote! { ( #(#bindings),* ) }, quote! { ( #(#reads),* ) })
                    }
                    Fields::Named(named) => {
                        let idents: Vec<_> = named.named.iter().map(|field| &field.ident).collect();
                        (
                            quote! { { #(#idents: #bindings),* } },
                            quote! { { #(#idents: #reads),* } },
                        )
                    }
                };
                write_arms.push(quote! {
                    #[allow(unused_variables)]
                    Self::#ident #pattern => #root::FieldWriter::new(#owner)
                        #(#writes)*
                        .finish_variant(#variant_name, serializer)
                });
                read_arms.push(quote! {
                    #variant_name #(| #aliases)* => ::core::result::Result::Ok(Self::#ident #build)
                });
            }
            (
                quote! { match self { #(#write_arms),* } },
                quote! {
                    let variant = #root::FieldReader::read_variant(#owner, deserializer)?;
                    let fields = variant.fields;
                    (|| -> ::core::result::Result<Self, #root::TaggedError> {
                        match variant.name.as_str() {
                            #(#read_arms,)*
                            other => ::core::result::Result::Err(fields.unknown_variant(other)),
                        }
                    })()
                },
            )
        }
        Data::Union(_) => {
            return Err(syn::Error::new_spanned(
                name,
                "Tagged does not support unions",
            ));
        }
    };

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let mut de_generics = input.generics.clone();
    de_generics.params.insert(0, syn::parse_quote!('de));
    let (de_impl_generics, _, _) = de_generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #root::serde::Serialize for #name #ty_generics #where_clause {
            fn serialize<__S: #root::serde::Serializer>(
                &self,
                serializer: __S,
            ) -> ::core::result::Result<__S::Ok, __S::Error> {
                #write
            }
        }

        impl #de_impl_generics #root::serde::Deserialize<'de> for #name #ty_generics #where_clause {
            fn deserialize<__D: #root::serde::Deserializer<'de>>(
                deserializer: __D,
            ) -> ::core::result::Result<Self, __D::Error> {
                let value = { #read };
                value.map_err(<__D::Error as #root::serde::de::Error>::custom)
            }
        }
    })
}

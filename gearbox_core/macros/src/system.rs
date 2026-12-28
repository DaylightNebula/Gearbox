//! Expands `#[system]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, Expr, Ident, ItemFn, Token, Type, bracketed, parse::{Parse, ParseStream}, punctuated::Punctuated, token::Bracket};

/// The arguments given to `#[system]`.
///
/// Fields:
/// * plugin: Plugin type the system belongs to
/// * schedule: `AppSchedule` variant the system runs in
/// * tags: Types the system is tagged with
/// * order: `SystemInstruction`s that order the system
pub struct SystemArgs {
    plugin: Type,
    schedule: Ident,
    tags: Vec<Type>,
    order: Vec<Expr>
}

impl Parse for SystemArgs {
    /// Parses `plugin, schedule`, then a `[tags]` list and ordering expressions.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let plugin = input.parse()?;
        input.parse::<Token![,]>()?;
        let mut args = Self { plugin, schedule: input.parse()?, tags: Vec::new(), order: Vec::new() };

        // anything in brackets is a list of tags, the rest are instructions
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() { break }

            if input.peek(Bracket) {
                let content;
                bracketed!(content in input);
                args.tags.extend(Punctuated::<Type, Token![,]>::parse_terminated(&content)?);
            } else {
                args.order.push(input.parse()?);
            }
        }
        Ok(args)
    }
}

/// Generates the registration for `item`, leaving the function as it is.
pub fn expand(args: SystemArgs, item: ItemFn) -> syn::Result<TokenStream> {
    // a generic function has no single type to register
    if !item.sig.generics.params.is_empty() {
        return Err(Error::new_spanned(&item.sig.generics, "a `#[system]` can't be generic, add it in `Plugin::build` instead"));
    }

    // a `#[cfg]` below this attribute must remove the registration along with the function
    let cfgs = item.attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg"));

    let SystemArgs { plugin, schedule, tags, order } = args;
    let name = &item.sig.ident;
    Ok(quote! {
        #item

        #(#cfgs)*
        const _: () = {
            ::gearbox::__private::inventory::submit! {
                ::gearbox::__private::PluginSystem {
                    plugin: || ::std::any::TypeId::of::<#plugin>(),
                    register: |app| {
                        let order = ::gearbox::anarchy::SystemInstruction::default();
                        #(let order = ::gearbox::anarchy::and(order, #order);)*
                        app.add_system_raw(
                            ::gearbox::AppSchedule::#schedule,
                            ::std::any::Any::type_id(&#name),
                            ::std::boxed::Box::new(::gearbox::anarchy::IntoSystem::into_system(#name)),
                            order,
                            [#(::std::any::TypeId::of::<#tags>()),*]
                        )
                    }
                }
            }
        };
    })
}

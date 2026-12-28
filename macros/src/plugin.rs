//! Expands `#[plugin]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, Expr, Ident, ItemStruct, Path, Token, parenthesized, parse::{Parse, ParseStream}, punctuated::Punctuated};

/// The options given to `#[plugin]`.
///
/// Fields:
/// * plugins: Plugins to add before anything else
/// * resources: Resources to add
/// * build: Function that finishes building the plugin
#[derive(Default)]
pub struct PluginArgs {
    plugins: Vec<Expr>,
    resources: Vec<Expr>,
    build: Option<Path>
}

impl Parse for PluginArgs {
    /// Parses `name(..)` options separated by commas.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut args = Self::default();
        while !input.is_empty() {
            let option: Ident = input.parse()?;
            let content;
            parenthesized!(content in input);

            match option.to_string().as_str() {
                "plugins" => args.plugins.extend(Punctuated::<Expr, Token![,]>::parse_terminated(&content)?),
                "resources" => args.resources.extend(Punctuated::<Expr, Token![,]>::parse_terminated(&content)?),
                "build" if args.build.is_some() => return Err(Error::new(option.span(), "`build` is given twice")),
                "build" => args.build = Some(content.parse()?),
                _ => return Err(Error::new(option.span(), "expected `plugins`, `resources` or `build`"))
            }

            if !input.is_empty() { input.parse::<Token![,]>()?; }
        }
        Ok(args)
    }
}

/// Generates the `Plugin` impl for `item`.
pub fn expand(args: PluginArgs, item: ItemStruct) -> syn::Result<TokenStream> {
    // systems are matched to one concrete plugin type
    if !item.generics.params.is_empty() {
        return Err(Error::new_spanned(&item.generics, "a `#[plugin]` struct can't be generic, implement `Plugin` by hand"));
    }

    let PluginArgs { plugins, resources, build } = args;
    let name = &item.ident;
    let build = build.map(|build| quote!(let app = #build(self, app);));
    Ok(quote! {
        #item

        impl ::gearbox::Plugin for #name {
            fn build(self, app: ::gearbox::App) -> ::gearbox::App {
                #(let app = app.add_plugin(#plugins);)*
                #(let app = app.add_resource(#resources);)*
                #build
                app.add_plugin_systems::<Self>()
            }
        }
    })
}

//! The `#[stage_test]` attribute of the end-to-end stage, re-exported as
//! `sl_e2e::stage_test`.
//!
//! An end-to-end test runs its stage once per backend, and a test of both
//! fake-grid flavours once per flavour as well. Written as one test, those two
//! to four cold runs ran one after the other inside one nextest test, so a
//! long stage held one of the end-to-end group's threads for all of them, and
//! a failure did not say which run it was. The attribute keeps the function
//! and adds a module of the same name holding one `#[test]` per run, each
//! calling the function with its backend pinned (`sl_e2e::backend::pinned`):
//!
//! ```text
//! #[sl_e2e::stage_test]                    <test>::in_process
//! fn <test>() -> Result<…>                 <test>::process
//!
//! #[sl_e2e::stage_test(each_fake_flavour)] <test>::second_life::in_process
//! fn <test>(flavour: ImitatedGrid) -> …    <test>::second_life::process
//!                                          <test>::open_sim::in_process
//!                                          <test>::open_sim::process
//! ```
//!
//! A pinned backend still answers to `SL_E2E_BACKEND`: a run the variable
//! leaves out skips. A stage that sets its own backends
//! (`StageBuilder::backends`) belongs in a plain `#[test]`.

use proc_macro::TokenStream;
use proc_macro2::{Ident, Span, TokenStream as TokenStream2};
use quote::quote;
use syn::{FnArg, ItemFn, parse_macro_input};

/// The backends a test runs on: the module each run's test is named by, and
/// the `sl_e2e::Backend` variant it pins.
const BACKENDS: [(&str, &str); 2] = [("in_process", "InProcess"), ("process", "Process")];

/// The fake grid's flavours an `each_fake_flavour` test runs on: the module
/// each flavour's tests sit in, and the `sl_e2e::ImitatedGrid` variant the
/// function is called with.
const FLAVOURS: [(&str, &str); 2] = [("second_life", "SecondLife"), ("open_sim", "OpenSim")];

/// Turns an end-to-end test function into one `#[test]` per backend, and with
/// `each_fake_flavour` into one per fake-grid flavour and backend; see the
/// crate documentation.
///
/// The function takes no arguments, or with `each_fake_flavour` the flavour
/// (`sl_e2e::ImitatedGrid`) alone, and returns anything a test may return.
#[proc_macro_attribute]
pub fn stage_test(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let function = parse_macro_input!(item as ItemFn);
    let each_fake_flavour = match parse_attribute(attribute.into()) {
        Ok(each_fake_flavour) => each_fake_flavour,
        Err(error) => return error.to_compile_error().into(),
    };
    match expand(&function, each_fake_flavour) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

/// Whether the attribute's arguments ask for each fake flavour: nothing, or
/// `each_fake_flavour`.
fn parse_attribute(attribute: TokenStream2) -> syn::Result<bool> {
    if attribute.is_empty() {
        return Ok(false);
    }
    let word: Ident = syn::parse2(attribute)?;
    if word == "each_fake_flavour" {
        Ok(true)
    } else {
        Err(syn::Error::new(
            word.span(),
            "#[stage_test] takes nothing or `each_fake_flavour`",
        ))
    }
}

/// The function, unchanged, followed by its module of runs.
fn expand(function: &ItemFn, each_fake_flavour: bool) -> syn::Result<TokenStream2> {
    let signature = &function.sig;
    if signature.asyncness.is_some() {
        return Err(syn::Error::new_spanned(
            signature.fn_token,
            "a stage test is synchronous: StageBuilder::run drives the async body",
        ));
    }
    if !signature.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &signature.generics,
            "a stage test takes no generic parameters",
        ));
    }
    let wanted = usize::from(each_fake_flavour);
    if signature.inputs.len() != wanted || signature.inputs.iter().any(is_receiver) {
        let message = if each_fake_flavour {
            "an each_fake_flavour stage test takes the flavour (sl_e2e::ImitatedGrid) alone"
        } else {
            "a stage test takes no arguments; one of each fake flavour takes the flavour \
             with #[stage_test(each_fake_flavour)]"
        };
        return Err(syn::Error::new_spanned(&signature.inputs, message));
    }
    let name = &signature.ident;
    let runs = if each_fake_flavour {
        let flavours = FLAVOURS.map(|(module, variant)| {
            let module = Ident::new(module, Span::call_site());
            let variant = Ident::new(variant, Span::call_site());
            let call = quote! { super::super::#name(::sl_e2e::ImitatedGrid::#variant) };
            let backends = backend_tests(&call, &format!("{name}` on the {module} flavour"));
            let doc = format!("The runs of `{name}` on the fake grid's {module} flavour.");
            quote! {
                #[doc = #doc]
                mod #module {
                    #backends
                }
            }
        });
        quote! { #(#flavours)* }
    } else {
        backend_tests(&quote! { super::#name() }, &format!("{name}`"))
    };
    let doc = format!("The runs of `{name}`, one test each, made by `#[stage_test]`.");
    Ok(quote! {
        #function

        #[doc = #doc]
        mod #name {
            #runs
        }
    })
}

/// One `#[test]` per backend, each making `call` with its backend pinned;
/// `what` ends the backtick-quoted name of what runs, for the docs.
fn backend_tests(call: &TokenStream2, what: &str) -> TokenStream2 {
    let tests = BACKENDS.map(|(test, variant)| {
        let test = Ident::new(test, Span::call_site());
        let variant = Ident::new(variant, Span::call_site());
        let doc = format!("`{what} on the {test} backend.");
        quote! {
            #[doc = #doc]
            #[test]
            fn #test() -> impl ::std::process::Termination {
                ::sl_e2e::backend::pinned(::sl_e2e::Backend::#variant, || #call)
            }
        }
    });
    quote! { #(#tests)* }
}

/// Whether `input` is `self` in any form.
const fn is_receiver(input: &FnArg) -> bool {
    matches!(input, FnArg::Receiver(_))
}

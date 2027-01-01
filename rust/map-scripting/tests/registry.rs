//! Build-time action and event registry.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill 8a: ids 0..n in registration order; spec(id) returns the spec"]
fn register_assigns_dense_ids_in_order() {}

#[test]
#[ignore = "fill 8a: every collision between actions, aliases and events is DuplicateName"]
fn duplicate_action_alias_or_event_names_refused() {}

#[test]
#[ignore = "fill 8a: empty, upper case, spaces, punctuation, >64 bytes: BadName"]
fn bad_names_refused() {}

#[test]
#[ignore = "fill 8a: min>max, NaN/inf float bounds, empty enum, zero Str max_len, default of wrong kind or out of range, enum default index past the names: BadParam naming action and param"]
fn bad_param_specs_refused() {}

#[test]
#[ignore = "fill 8a: DuplicateParam"]
fn duplicate_param_names_refused() {}

#[test]
#[ignore = "fill 8a: resolve(old) = (id, Some(since)); alias to an unregistered name is UnknownAliasTarget"]
fn alias_resolves_with_since_and_unknown_target_refused() {}

#[test]
#[ignore = "fill 8a: Door_Toggle does not resolve door_toggle"]
fn resolution_is_exact_and_case_sensitive() {}

#[test]
#[ignore = "fill 8a: an FnMut closure and a struct implementing ActionHandler both register and are invoked through the runtime"]
fn closures_and_handler_types_both_register() {}

#[test]
#[ignore = "fill 8a: a new registry has zero actions and events: the crate binds nothing to Commands, Cvars, Net or entity fields"]
fn registry_exposes_no_builtin_actions() {}
